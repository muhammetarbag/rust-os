//! Ağ yığını: Ethernet, ARP, IPv4 (bölünme yok), ICMP (yankı), UDP ve UDP soketleri; TCP `tcp.rs`'te.
//! Sabit adres yapılandırması QEMU'nun kullanıcı modu ağına göre (10.0.2.15/24, ağ geçidi 10.0.2.2).
//! Gelen paketler `netd` iş parçacığı tarafından (her zamanlayıcı vuruşunda) işlenir.

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering};

use crate::files::Handle;
use crate::sync::SpinLock;
use crate::syscall::{EADDRINUSE, EAGAIN, EHOSTUNREACH, EINTR, EINVAL, EMSGSIZE, ENOTSOCK, ETIMEDOUT};
use crate::vfs::Errno;
use crate::waitqueue::WaitQueue;
use crate::{dhcp, pit, println, scheduler, tcp, time, virtio_net};

/// Ağ yapılandırması: açılışta DHCP ile öğrenilir; DHCP yanıtı gelmezse QEMU kullanıcı modu ağının sabit değerleri kalır.
#[derive(Clone, Copy)]
pub struct Config {
    pub ip: [u8; 4],
    pub netmask: [u8; 4],
    pub gateway: [u8; 4],
    pub dns: [u8; 4],
    pub dhcp: bool,
    /// DHCP kira süresi (saniye); sabit yapılandırmada 0.
    pub lease: u32,
}

pub const DEFAULT_CONFIG: Config = Config {
    ip: [10, 0, 2, 15],
    netmask: [255, 255, 255, 0],
    gateway: [10, 0, 2, 2],
    dns: [10, 0, 2, 3],
    dhcp: false,
    lease: 0,
};

static CONFIG: SpinLock<Config> = SpinLock::new(DEFAULT_CONFIG);

pub fn config() -> Config {
    *CONFIG.lock()
}

pub fn local_ip() -> [u8; 4] {
    CONFIG.lock().ip
}

/// 127.0.0.0/8 ya da kendi adresimiz: paket ağa çıkmaz, yerel kuyruktan geri döner.
pub fn is_local(ip: [u8; 4]) -> bool {
    ip[0] == 127 || (ip != [0; 4] && ip == local_ip())
}

/// `destination`'a giden paketlerin kaynak adresi: yerel hedeflerde hedefin kendisi (Linux gibi), ötekilerde kendi adresimiz.
pub fn source_for(destination: [u8; 4]) -> [u8; 4] {
    if is_local(destination) { destination } else { local_ip() }
}

/// Yerel (loopback) paketler: `send_ip` ekler, `process_incoming` işler.
static LOOPBACK: SpinLock<VecDeque<Vec<u8>>> = SpinLock::new(VecDeque::new());

pub(crate) fn set_config(config: Config) {
    *CONFIG.lock() = config;
    ARP_CACHE.lock().clear(); // eski alt ağın girdileri geçersiz
}

/// Kira yenilenince yalnızca kira süresini günceller (ARP önbelleği ve adres korunur).
pub(crate) fn set_lease(lease: u32) {
    CONFIG.lock().lease = lease;
}

/// DHCP başlarken adres 0.0.0.0 olur (gönderilen paketlerin kaynağı böyle çıkar).
pub(crate) fn clear_ip() {
    CONFIG.lock().ip = [0; 4];
}
const BROADCAST_MAC: [u8; 6] = [0xFF; 6];

const ETHERTYPE_IPV4: u16 = 0x0800;
const ETHERTYPE_ARP: u16 = 0x0806;
const PROTOCOL_ICMP: u8 = 1;
const PROTOCOL_UDP: u8 = 17;
const ICMP_ECHO_REPLY: u8 = 0;
const ICMP_ECHO_REQUEST: u8 = 8;
const PING_IDENTIFIER: u16 = 0x4242;
const PING_TIMEOUT_TICKS: u64 = 200;
const ARP_TIMEOUT_TICKS: u64 = 100;
const MAX_UDP_PAYLOAD: usize = 1472;
const MAX_QUEUED_DATAGRAMS: usize = 64;
const FIRST_EPHEMERAL_PORT: u16 = 49152;

static ARP_CACHE: SpinLock<Vec<([u8; 4], [u8; 6])>> = SpinLock::new(Vec::new());
static PING_REPLY: SpinLock<Option<([u8; 4], u16, u16)>> = SpinLock::new(None);
static IP_IDENTIFICATION: AtomicU16 = AtomicU16::new(1);
static NEXT_EPHEMERAL: AtomicU16 = AtomicU16::new(FIRST_EPHEMERAL_PORT);
static SOCKETS: SpinLock<Vec<Arc<UdpInner>>> = SpinLock::new(Vec::new());

/// Ağ kartını başlatır ve paket işleme iş parçacığını açar. Kart yoksa `false`.
pub fn init() -> bool {
    let Some(mac) = virtio_net::init() else {
        return false;
    };
    println!(
        "ag: virtio-net {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}, ip {}.{}.{}.{}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5], DEFAULT_CONFIG.ip[0], DEFAULT_CONFIG.ip[1], DEFAULT_CONFIG.ip[2], DEFAULT_CONFIG.ip[3]
    );
    NETD_ID.store(scheduler::spawn(netd), Ordering::Relaxed);
    dhcp::start();
    true
}

pub fn info() -> Option<([u8; 6], Config)> {
    virtio_net::mac().map(|mac| (mac, config()))
}

// ---- ağ iş parçacığı ve olay bildirimi ----

static NETD_ID: AtomicU64 = AtomicU64::new(0);
/// Alım kesmesi geldi, `netd` henüz toplamadı.
static RX_PENDING: AtomicBool = AtomicBool::new(false);
/// Ağ olayı (işlenen paket) bekleyen görevler (ping, ARP çözümü): `netd` paket işleyince uyandırılırlar.
static NET_WAITERS: SpinLock<Vec<u64>> = SpinLock::new(Vec::new());

/// Alım kesmesi işleyicisinden: `netd` uyuyorsa hemen uyandırılır; çalışıyorsa bayrak sayesinde uyumadan bir tur daha atar.
pub fn on_interrupt() {
    RX_PENDING.store(true, Ordering::Release);
    let id = NETD_ID.load(Ordering::Relaxed);
    if id != 0 {
        scheduler::wake_sleeping(id);
    }
}

/// En çok `ticks` vuruş uyur; `netd` bir paket işleyince erken uyanır.
fn wait_for_activity(ticks: u64) {
    wait_for_activity_unless(ticks, || false);
}

/// Bekleyenler listesine ÖNCE yazılır, koşul SONRA (kesmeler kapalıyken) denetlenir: koşulu sağlayan paketin işlenmesiyle
/// uykuya dalma arasında yarış olmaz.
fn wait_for_activity_unless(ticks: u64, done: impl Fn() -> bool) {
    let id = scheduler::current_id();
    NET_WAITERS.lock().push(id);
    scheduler::sleep_unless(ticks, done);
    NET_WAITERS.lock().retain(|&waiter| waiter != id);
}

fn notify_activity() {
    let waiters = core::mem::take(&mut *NET_WAITERS.lock());
    for id in waiters {
        scheduler::wake_sleeping(id);
    }
}

/// Kesme gelmişse hemen, gelmemişse en çok bir zamanlayıcı vuruşu sonra paketleri toplar (TCP zamanlayıcıları da
/// her turda çalışır).
fn netd() {
    loop {
        if process_incoming() > 0 {
            notify_activity();
        }
        tcp::tick();
        scheduler::sleep_unless(1, || RX_PENDING.swap(false, Ordering::AcqRel));
    }
}

/// Kartın aldığı tüm çerçeveleri işler; işlenen çerçeve sayısını döndürür.
pub fn process_incoming() -> usize {
    let frames = virtio_net::poll();
    let mut count = frames.len();
    for frame in frames {
        handle_frame(&frame);
    }
    // Yerel paketler; işlenirken yenileri eklenebilir (ACK gibi), kuyruk boşalana kadar sürer
    loop {
        let Some(packet) = LOOPBACK.lock().pop_front() else {
            break;
        };
        handle_ipv4(&packet, [0; 6]);
        count += 1;
    }
    count
}

fn handle_frame(frame: &[u8]) {
    if frame.len() < 14 {
        return;
    }
    let destination: [u8; 6] = frame[0..6].try_into().unwrap();
    let source: [u8; 6] = frame[6..12].try_into().unwrap();
    let Some(mac) = virtio_net::mac() else {
        return;
    };
    if destination != mac && destination != BROADCAST_MAC {
        return;
    }
    match u16::from_be_bytes([frame[12], frame[13]]) {
        ETHERTYPE_ARP => handle_arp(&frame[14..]),
        ETHERTYPE_IPV4 => handle_ipv4(&frame[14..], source),
        _ => {}
    }
}

// ---- yardımcılar ----

pub(crate) fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut chunks = data.chunks_exact(2);
    for pair in &mut chunks {
        sum += u16::from_be_bytes([pair[0], pair[1]]) as u32;
    }
    if let [last] = chunks.remainder() {
        sum += (*last as u32) << 8;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

fn on_link(ip: [u8; 4]) -> bool {
    let config = config();
    (0..4).all(|index| ip[index] & config.netmask[index] == config.ip[index] & config.netmask[index])
}

fn next_hop(destination: [u8; 4]) -> [u8; 4] {
    if on_link(destination) { destination } else { config().gateway }
}

fn learn(ip: [u8; 4], mac: [u8; 6]) {
    let mut cache = ARP_CACHE.lock();
    match cache.iter_mut().find(|(known, _)| *known == ip) {
        Some(entry) => entry.1 = mac,
        None => cache.push((ip, mac)),
    }
}

fn lookup(ip: [u8; 4]) -> Option<[u8; 6]> {
    ARP_CACHE.lock().iter().find(|(known, _)| *known == ip).map(|(_, mac)| *mac)
}

fn send_ethernet(destination: [u8; 6], ethertype: u16, payload: &[u8]) -> Result<(), ()> {
    let source = virtio_net::mac().ok_or(())?;
    let mut frame = Vec::with_capacity(14 + payload.len().max(46));
    frame.extend_from_slice(&destination);
    frame.extend_from_slice(&source);
    frame.extend_from_slice(&ethertype.to_be_bytes());
    frame.extend_from_slice(payload);
    if frame.len() < 60 {
        frame.resize(60, 0); // en küçük Ethernet çerçevesi
    }
    virtio_net::send(&frame)
}

// ---- ARP ----

fn send_arp(operation: u16, target_mac: [u8; 6], target_ip: [u8; 4]) {
    let Some(mac) = virtio_net::mac() else {
        return;
    };
    let mut packet = Vec::with_capacity(28);
    packet.extend_from_slice(&1u16.to_be_bytes()); // Ethernet
    packet.extend_from_slice(&ETHERTYPE_IPV4.to_be_bytes());
    packet.extend_from_slice(&[6, 4]);
    packet.extend_from_slice(&operation.to_be_bytes());
    packet.extend_from_slice(&mac);
    packet.extend_from_slice(&local_ip());
    packet.extend_from_slice(&target_mac);
    packet.extend_from_slice(&target_ip);
    let destination = if operation == 1 { BROADCAST_MAC } else { target_mac };
    let _ = send_ethernet(destination, ETHERTYPE_ARP, &packet);
}

fn handle_arp(packet: &[u8]) {
    if packet.len() < 28 || u16::from_be_bytes([packet[0], packet[1]]) != 1 || u16::from_be_bytes([packet[2], packet[3]]) != ETHERTYPE_IPV4 {
        return;
    }
    let operation = u16::from_be_bytes([packet[6], packet[7]]);
    let sender_mac: [u8; 6] = packet[8..14].try_into().unwrap();
    let sender_ip: [u8; 4] = packet[14..18].try_into().unwrap();
    let target_ip: [u8; 4] = packet[24..28].try_into().unwrap();
    learn(sender_ip, sender_mac);
    if operation == 1 && target_ip == local_ip() && target_ip != [0; 4] {
        send_arp(2, sender_mac, sender_ip);
    }
}

/// `ip` için bir sonraki sekmenin MAC adresini bulur; gerekirse ARP sorgusu yapıp bekler.
fn resolve(ip: [u8; 4]) -> Option<[u8; 6]> {
    let hop = next_hop(ip);
    if let Some(mac) = lookup(hop) {
        return Some(mac);
    }
    let start = pit::ticks();
    let mut last_request = None;
    while pit::ticks() - start < ARP_TIMEOUT_TICKS {
        if last_request.is_none_or(|sent| pit::ticks() - sent >= 20) {
            send_arp(1, [0; 6], hop);
            last_request = Some(pit::ticks());
        }
        process_incoming();
        if let Some(mac) = lookup(hop) {
            return Some(mac);
        }
        wait_for_activity(1);
    }
    None
}

// ---- IPv4 ----

pub(crate) fn send_ip(destination: [u8; 4], protocol: u8, payload: &[u8]) -> Result<(), Errno> {
    let broadcast = destination == [255, 255, 255, 255];
    let local = is_local(destination);
    let mac = if broadcast || local { BROADCAST_MAC } else { resolve(destination).ok_or(EHOSTUNREACH)? };
    let total = 20 + payload.len();
    let mut packet = Vec::with_capacity(total);
    packet.extend_from_slice(&[0x45, 0]);
    packet.extend_from_slice(&(total as u16).to_be_bytes());
    packet.extend_from_slice(&IP_IDENTIFICATION.fetch_add(1, Ordering::Relaxed).to_be_bytes());
    packet.extend_from_slice(&0x4000u16.to_be_bytes()); // bölme yok
    packet.extend_from_slice(&[64, protocol, 0, 0]);
    packet.extend_from_slice(&source_for(destination));
    packet.extend_from_slice(&destination);
    let header_checksum = checksum(&packet[..20]);
    packet[10..12].copy_from_slice(&header_checksum.to_be_bytes());
    packet.extend_from_slice(payload);
    if local {
        LOOPBACK.lock().push_back(packet);
        on_interrupt(); // netd'yi uyandır
        return Ok(());
    }
    send_ethernet(mac, ETHERTYPE_IPV4, &packet).map_err(|()| EHOSTUNREACH)
}

fn handle_ipv4(packet: &[u8], source_mac: [u8; 6]) {
    if packet.len() < 20 || packet[0] >> 4 != 4 {
        return;
    }
    let header_length = (packet[0] & 0x0F) as usize * 4;
    let total = u16::from_be_bytes([packet[2], packet[3]]) as usize;
    if header_length < 20 || total < header_length || total > packet.len() || checksum(&packet[..header_length]) != 0 {
        return;
    }
    if u16::from_be_bytes([packet[6], packet[7]]) & 0x3FFF != 0 {
        return; // bölünmüş paketler desteklenmiyor
    }
    let source: [u8; 4] = packet[12..16].try_into().unwrap();
    let destination: [u8; 4] = packet[16..20].try_into().unwrap();
    if !is_local(destination) && destination != [255, 255, 255, 255] && destination[3] != 255 {
        return;
    }
    // Çerçeveyi gönderen bir sonraki sekmedir: yanıtlarken ARP sorgusuna gerek kalmasın (yerel paketlerde çerçeve yok).
    if source_mac != [0; 6] {
        learn(next_hop(source), source_mac);
    }

    let payload = &packet[header_length..total];
    match packet[9] {
        PROTOCOL_ICMP => handle_icmp(source, payload),
        PROTOCOL_UDP => handle_udp(source, payload),
        tcp::PROTOCOL_TCP => tcp::handle_segment(source, destination, payload),
        _ => {}
    }
}

/// Çekirdek içi istemciler (DHCP) için ham UDP gönderimi.
pub(crate) fn send_udp(destination: [u8; 4], source_port: u16, destination_port: u16, data: &[u8]) -> Result<(), Errno> {
    let length = 8 + data.len();
    let mut packet = Vec::with_capacity(length);
    packet.extend_from_slice(&source_port.to_be_bytes());
    packet.extend_from_slice(&destination_port.to_be_bytes());
    packet.extend_from_slice(&(length as u16).to_be_bytes());
    packet.extend_from_slice(&[0, 0]);
    packet.extend_from_slice(data);
    send_ip(destination, PROTOCOL_UDP, &packet)
}

// ---- ICMP ----

fn icmp_packet(kind: u8, identifier: u16, sequence: u16, data: &[u8]) -> Vec<u8> {
    let mut packet = Vec::with_capacity(8 + data.len());
    packet.extend_from_slice(&[kind, 0, 0, 0]);
    packet.extend_from_slice(&identifier.to_be_bytes());
    packet.extend_from_slice(&sequence.to_be_bytes());
    packet.extend_from_slice(data);
    let sum = checksum(&packet);
    packet[2..4].copy_from_slice(&sum.to_be_bytes());
    packet
}

fn handle_icmp(source: [u8; 4], packet: &[u8]) {
    if packet.len() < 8 || checksum(packet) != 0 {
        return;
    }
    let identifier = u16::from_be_bytes([packet[4], packet[5]]);
    let sequence = u16::from_be_bytes([packet[6], packet[7]]);
    match packet[0] {
        ICMP_ECHO_REQUEST => {
            let reply = icmp_packet(ICMP_ECHO_REPLY, identifier, sequence, &packet[8..]);
            let _ = send_ip(source, PROTOCOL_ICMP, &reply);
        }
        ICMP_ECHO_REPLY => *PING_REPLY.lock() = Some((source, identifier, sequence)),
        _ => {}
    }
}

/// `ip` adresine bir yankı isteği gönderir ve yanıtı bekler; dönen değer, geçen süredir (mikrosaniye, TSC ile ölçülür).
pub fn ping(ip: [u8; 4], sequence: u16) -> Result<u64, Errno> {
    *PING_REPLY.lock() = None;
    let data: Vec<u8> = (0..32u8).collect();
    let request = icmp_packet(ICMP_ECHO_REQUEST, PING_IDENTIFIER, sequence, &data);
    let start_ticks = pit::ticks();
    let start = time::micros();
    send_ip(ip, PROTOCOL_ICMP, &request)?;
    // Yanıtı yalnızca ağ iş parçacığı (`netd`) işler; ping onun uyandırmasını bekler. Böylece ölçülen süre, paketin
    // gelişinden `netd`'nin uyanıp işlemesine kadar geçen gecikmeyi (kesme: ~µs, yoklama: <= 10 ms) içerir.
    let received = || *PING_REPLY.lock() == Some((ip, PING_IDENTIFIER, sequence));
    while pit::ticks() - start_ticks < PING_TIMEOUT_TICKS {
        if received() {
            return Ok(time::micros() - start);
        }
        if scheduler::has_pending_signal() {
            return Err(EINTR);
        }
        wait_for_activity_unless(1, received);
    }
    Err(ETIMEDOUT)
}

// ---- UDP ve soketler ----

struct Datagram {
    source: [u8; 4],
    port: u16,
    data: Vec<u8>,
}

struct UdpInner {
    port: SpinLock<u16>,
    queue: SpinLock<VecDeque<Datagram>>,
    waiters: WaitQueue,
    /// `SO_RCVTIMEO` (vuruş); 0 = sınırsız.
    recv_timeout: AtomicU64,
}

fn handle_udp(source: [u8; 4], packet: &[u8]) {
    if packet.len() < 8 {
        return;
    }
    let source_port = u16::from_be_bytes([packet[0], packet[1]]);
    let destination_port = u16::from_be_bytes([packet[2], packet[3]]);
    let length = u16::from_be_bytes([packet[4], packet[5]]) as usize;
    if length < 8 || length > packet.len() {
        return;
    }
    if destination_port == dhcp::CLIENT_PORT {
        dhcp::handle_reply(&packet[8..length]);
        return;
    }
    let socket = SOCKETS.lock().iter().find(|socket| *socket.port.lock() == destination_port).cloned();
    if let Some(socket) = socket {
        let mut queue = socket.queue.lock();
        if queue.len() < MAX_QUEUED_DATAGRAMS {
            queue.push_back(Datagram {
                source,
                port: source_port,
                data: packet[8..length].to_vec(),
            });
        }
        drop(queue);
        socket.waiters.wake_all();
        crate::poll::notify();
    }
}

/// UDP soketi: `bind`, `sendto` ve `recvfrom` ile kullanılır.
pub struct UdpSocket {
    inner: Arc<UdpInner>,
}

impl UdpSocket {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(UdpInner {
                port: SpinLock::new(0),
                queue: SpinLock::new(VecDeque::new()),
                waiters: WaitQueue::new(),
                recv_timeout: AtomicU64::new(0),
            }),
        }
    }

    fn bound_port(&self) -> u16 {
        *self.inner.port.lock()
    }

    fn do_bind(&self, requested: u16) -> Result<(), Errno> {
        if self.bound_port() != 0 {
            return Err(EINVAL);
        }
        let mut sockets = SOCKETS.lock();
        let port = if requested == 0 {
            // geçici port: boş birini bul
            let mut chosen = None;
            for _ in 0..=u16::MAX - FIRST_EPHEMERAL_PORT {
                let mut candidate = NEXT_EPHEMERAL.fetch_add(1, Ordering::Relaxed);
                if candidate < FIRST_EPHEMERAL_PORT {
                    candidate = FIRST_EPHEMERAL_PORT;
                    NEXT_EPHEMERAL.store(FIRST_EPHEMERAL_PORT + 1, Ordering::Relaxed);
                }
                if !sockets.iter().any(|socket| *socket.port.lock() == candidate) {
                    chosen = Some(candidate);
                    break;
                }
            }
            chosen.ok_or(EADDRINUSE)?
        } else {
            if sockets.iter().any(|socket| *socket.port.lock() == requested) {
                return Err(EADDRINUSE);
            }
            requested
        };
        *self.inner.port.lock() = port;
        sockets.push(self.inner.clone());
        Ok(())
    }
}

impl Drop for UdpSocket {
    fn drop(&mut self) {
        SOCKETS.lock().retain(|socket| !Arc::ptr_eq(socket, &self.inner));
    }
}

impl Handle for UdpSocket {
    fn read(&self, _buffer: &mut [u8]) -> Result<usize, Errno> {
        Err(ENOTSOCK) // soketler recvfrom/sendto ile kullanılır
    }

    fn write(&self, _buffer: &[u8]) -> Result<usize, Errno> {
        Err(ENOTSOCK)
    }

    fn bind(&self, port: u16) -> Result<(), Errno> {
        self.do_bind(port)
    }

    fn set_recv_timeout(&self, ticks: u64) -> Result<(), Errno> {
        self.inner.recv_timeout.store(ticks, Ordering::Relaxed);
        Ok(())
    }

    fn send_to(&self, ip: [u8; 4], port: u16, data: &[u8]) -> Result<usize, Errno> {
        if data.len() > MAX_UDP_PAYLOAD {
            return Err(EMSGSIZE);
        }
        if self.bound_port() == 0 {
            self.do_bind(0)?;
        }
        let length = 8 + data.len();
        let mut packet = Vec::with_capacity(length);
        packet.extend_from_slice(&self.bound_port().to_be_bytes());
        packet.extend_from_slice(&port.to_be_bytes());
        packet.extend_from_slice(&(length as u16).to_be_bytes());
        packet.extend_from_slice(&[0, 0]); // sağlama toplamı yok (IPv4'te geçerli)
        packet.extend_from_slice(data);
        send_ip(ip, PROTOCOL_UDP, &packet)?;
        Ok(data.len())
    }

    fn poll_mask(&self) -> u32 {
        crate::poll::POLLOUT | if self.inner.queue.lock().is_empty() { 0 } else { crate::poll::POLLIN }
    }

    fn recv_from(&self, buffer: &mut [u8]) -> Result<(usize, [u8; 4], u16), Errno> {
        let mut received = None;
        let timeout = self.inner.recv_timeout.load(Ordering::Relaxed);
        if timeout == 0 {
            self.inner.waiters.wait_until(|| {
                received = self.inner.queue.lock().pop_front();
                received.is_some()
            });
        } else {
            // Zaman aşımlı bekleme: her vuruşta kuyruğa bakılır
            let deadline = pit::ticks() + timeout;
            loop {
                received = self.inner.queue.lock().pop_front();
                if received.is_some() || scheduler::has_pending_signal() {
                    break;
                }
                if pit::ticks() >= deadline {
                    return Err(EAGAIN);
                }
                scheduler::sleep(1);
            }
        }
        // Veri yoksa bekleme bir sinyalle bölünmüştür.
        let datagram = received.ok_or(EINTR)?;
        let count = buffer.len().min(datagram.data.len());
        buffer[..count].copy_from_slice(&datagram.data[..count]);
        Ok((count, datagram.source, datagram.port))
    }
}
