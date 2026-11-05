//! DHCP istemcisi (RFC 2131): DISCOVER → OFFER → REQUEST → ACK. Adres, alt ağ maskesi, ağ geçidi, DNS sunucusu ve
//! kira süresi öğrenilir. Yanıt gelmezse `net::DEFAULT_CONFIG` (QEMU kullanıcı modu ağı) kalır.
//! Kira yenileme (RFC 2131 4.4.5): T1 = kiranın yarısında sunucuya doğrudan (unicast) `REQUEST` (ciaddr dolu), T2 = 7/8'inde
//! yayın (REBINDING); `NAK` ya da kira bitince adres bırakılır ve baştan keşif yapılır.
//! İstemci bir çekirdek iş parçacığıdır; yanıtlar `netd` tarafından (`net::handle_udp` → `handle_reply`) alınır.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::net::{self, Config};
use crate::sync::SpinLock;
use crate::{pit, println, scheduler, virtio_net};

pub const CLIENT_PORT: u16 = 68;
const SERVER_PORT: u16 = 67;
const MAGIC_COOKIE: [u8; 4] = [0x63, 0x82, 0x53, 0x63];
const BROADCAST: [u8; 4] = [255, 255, 255, 255];

const DISCOVER: u8 = 1;
const OFFER: u8 = 2;
const REQUEST: u8 = 3;
const ACK: u8 = 5;
const NAK: u8 = 6;

const ATTEMPTS: u64 = 4;

static STARTED: AtomicBool = AtomicBool::new(false);
static DONE: AtomicBool = AtomicBool::new(false);
static REPLY: SpinLock<Option<Reply>> = SpinLock::new(None);

#[derive(Clone, Copy)]
struct Reply {
    kind: u8,
    xid: u32,
    your_ip: [u8; 4],
    netmask: Option<[u8; 4]>,
    router: Option<[u8; 4]>,
    dns: Option<[u8; 4]>,
    lease: Option<u32>,
    server: Option<[u8; 4]>,
}

pub fn start() {
    STARTED.store(true, Ordering::Release);
    scheduler::spawn(client);
}

/// DHCP bitene (başarılı ya da yedek yapılandırmaya düşerek) kadar bekler; kabuk açılmadan önce çağrılır.
pub fn wait_until_done() {
    while STARTED.load(Ordering::Acquire) && !DONE.load(Ordering::Acquire) {
        scheduler::sleep(1);
    }
}

fn four(bytes: &[u8]) -> Option<[u8; 4]> {
    bytes.get(..4)?.try_into().ok()
}

/// Gelen UDP 68 numaralı port yükü (`netd` çağırır).
pub fn handle_reply(payload: &[u8]) {
    if payload.len() < 240 || payload[0] != 2 || payload[236..240] != MAGIC_COOKIE {
        return;
    }
    let Some(mac) = virtio_net::mac() else {
        return;
    };
    if payload[28..34] != mac {
        return;
    }
    let mut reply = Reply {
        kind: 0,
        xid: u32::from_be_bytes(payload[4..8].try_into().unwrap()),
        your_ip: payload[16..20].try_into().unwrap(),
        netmask: None,
        router: None,
        dns: None,
        lease: None,
        server: None,
    };
    let mut index = 240;
    while index < payload.len() {
        let code = payload[index];
        if code == 255 {
            break;
        }
        if code == 0 {
            index += 1;
            continue;
        }
        let Some(&length) = payload.get(index + 1) else {
            return;
        };
        let Some(data) = payload.get(index + 2..index + 2 + length as usize) else {
            return;
        };
        match code {
            53 => reply.kind = *data.first().unwrap_or(&0),
            1 => reply.netmask = four(data),
            3 => reply.router = four(data),
            6 => reply.dns = four(data),
            51 => reply.lease = four(data).map(u32::from_be_bytes),
            54 => reply.server = four(data),
            _ => {}
        }
        index += 2 + length as usize;
    }
    *REPLY.lock() = Some(reply);
}

/// `ciaddr`: yenilemede mevcut adres (aksi hâlde sıfır); `broadcast`: yanıtın yayın olarak gelmesi istenir (adresi olmayan istemci).
fn packet(kind: u8, xid: u32, requested: Option<([u8; 4], [u8; 4])>, ciaddr: [u8; 4], broadcast: bool) -> Option<Vec<u8>> {
    let mac = virtio_net::mac()?;
    let mut data = Vec::with_capacity(300);
    data.extend_from_slice(&[1, 1, 6, 0]); // op: istek, Ethernet, adres uzunluğu 6, hops
    data.extend_from_slice(&xid.to_be_bytes());
    data.extend_from_slice(&[0, 0]); // secs
    data.extend_from_slice(&(if broadcast { 0x8000u16 } else { 0 }).to_be_bytes()); // flags
    data.extend_from_slice(&ciaddr);
    data.extend_from_slice(&[0; 12]); // yiaddr, siaddr, giaddr
    data.extend_from_slice(&mac);
    data.extend_from_slice(&[0; 10]); // chaddr dolgusu
    data.extend_from_slice(&[0; 192]); // sname + file
    data.extend_from_slice(&MAGIC_COOKIE);
    data.extend_from_slice(&[53, 1, kind]);
    if let Some((address, server)) = requested {
        data.extend_from_slice(&[50, 4]);
        data.extend_from_slice(&address);
        data.extend_from_slice(&[54, 4]);
        data.extend_from_slice(&server);
    }
    data.extend_from_slice(&[55, 4, 1, 3, 6, 51]); // istenen: maske, yönlendirici, DNS, kira
    data.push(255);
    Some(data)
}

/// `kind` türünde, `xid` eşleşen bir yanıtı en çok `ticks` vuruş bekler.
fn wait_for(kind: u8, xid: u32, ticks: u64) -> Option<Reply> {
    let start = pit::ticks();
    while pit::ticks() - start < ticks {
        net::process_incoming();
        let taken = REPLY.lock().take();
        if let Some(reply) = taken {
            if reply.xid == xid && (reply.kind == kind || reply.kind == NAK) {
                return Some(reply);
            }
        }
        scheduler::sleep(1);
    }
    None
}

/// Keşif: DISCOVER → OFFER → REQUEST → ACK. Başarılıysa ACK yanıtını döndürür.
fn acquire(xid: u32) -> Option<Reply> {
    for attempt in 1..=ATTEMPTS {
        let Some(discover) = packet(DISCOVER, xid, None, [0; 4], true) else {
            return None;
        };
        let _ = net::send_udp(BROADCAST, CLIENT_PORT, SERVER_PORT, &discover);
        let Some(offer) = wait_for(OFFER, xid, 100 * attempt) else {
            continue;
        };
        if offer.kind != OFFER {
            continue;
        }
        let server = offer.server.or(offer.router).unwrap_or(BROADCAST);
        let Some(request) = packet(REQUEST, xid, Some((offer.your_ip, server)), [0; 4], true) else {
            return None;
        };
        let _ = net::send_udp(BROADCAST, CLIENT_PORT, SERVER_PORT, &request);
        if let Some(ack) = wait_for(ACK, xid, 200) {
            if ack.kind == ACK {
                return Some(ack);
            }
        }
    }
    None
}

fn config_from(ack: &Reply) -> Config {
    let defaults = net::DEFAULT_CONFIG;
    Config {
        ip: ack.your_ip,
        netmask: ack.netmask.unwrap_or(defaults.netmask),
        gateway: ack.router.or(ack.server).unwrap_or(defaults.gateway),
        dns: ack.dns.unwrap_or(ack.router.unwrap_or(defaults.dns)),
        dhcp: true,
        lease: ack.lease.unwrap_or(0),
    }
}

/// Kira yönetimi: T1'de yenile, yanıt gelmezse saniyede bir tekrarla (T2'den sonra yayınla). Kira bitince ya da
/// sunucu reddedince (NAK) döner; çağıran adresi bırakıp baştan keşfeder.
fn maintain(server: [u8; 4], mut config: Config, mut xid: u32) {
    loop {
        let lease_ticks = config.lease as u64 * 100;
        let granted = pit::ticks();
        scheduler::sleep(lease_ticks / 2);
        xid = xid.wrapping_add(1);
        loop {
            let elapsed = pit::ticks() - granted;
            if elapsed >= lease_ticks {
                println!("dhcp: kira doldu, adres birakildi");
                return;
            }
            let rebinding = elapsed >= lease_ticks * 7 / 8;
            let Some(request) = packet(REQUEST, xid, None, config.ip, false) else {
                return;
            };
            let _ = net::send_udp(if rebinding { BROADCAST } else { server }, CLIENT_PORT, SERVER_PORT, &request);
            match wait_for(ACK, xid, 100) {
                Some(reply) if reply.kind == ACK => {
                    config.lease = reply.lease.unwrap_or(config.lease);
                    net::set_lease(config.lease);
                    println!("dhcp: kira yenilendi, {} sn", config.lease);
                    break;
                }
                Some(_) => {
                    println!("dhcp: kira reddedildi, yeniden araniyor");
                    return;
                }
                None => {}
            }
        }
    }
}

fn client() {
    let mut xid = (pit::ticks() as u32).wrapping_mul(2_654_435_761).wrapping_add(0x5EED);
    loop {
        net::clear_ip();
        let Some(ack) = acquire(xid) else {
            break;
        };
        let config = config_from(&ack);
        net::set_config(config);
        println!(
            "dhcp: ip {}.{}.{}.{}, maske {}.{}.{}.{}, ag gecidi {}.{}.{}.{}, dns {}.{}.{}.{}, kira {} sn",
            config.ip[0], config.ip[1], config.ip[2], config.ip[3],
            config.netmask[0], config.netmask[1], config.netmask[2], config.netmask[3],
            config.gateway[0], config.gateway[1], config.gateway[2], config.gateway[3],
            config.dns[0], config.dns[1], config.dns[2], config.dns[3],
            config.lease
        );
        DONE.store(true, Ordering::Release);
        if config.lease == 0 {
            return; // süresiz kira: yenileme yok
        }
        maintain(ack.server.or(ack.router).unwrap_or(BROADCAST), config, xid);
        xid = xid.wrapping_add(7);
    }
    net::set_config(net::DEFAULT_CONFIG);
    println!("dhcp: yanit yok, sabit yapilandirma kullaniliyor (10.0.2.15)");
    DONE.store(true, Ordering::Release);
}
