//! Ağ sistem çağrıları: Linux numaralı `socket`/`bind`/`sendto`/`recvfrom` (yalnızca IPv4 UDP) ve bu OS'a
//! özgü `ping` ile `netinfo`.

use alloc::string::String;
use alloc::sync::Arc;

use crate::files::Handle;
use crate::net::{self, UdpSocket};
use crate::tcp::TcpSocket;
use crate::syscall::{EAFNOSUPPORT, EBADF, EFAULT, EINVAL, ENAMETOOLONG, ENODEV, ESOCKTNOSUPPORT};
use crate::{process, scheduler, unix_sock::UnixSocket};

const AF_UNIX: u64 = 1;
const AF_INET: u64 = 2;
const SOCK_STREAM: u64 = 1;
const SOCK_DGRAM: u64 = 2;
const SOCKADDR_LENGTH: usize = 16;
const SOCKADDR_UN_LENGTH: usize = 110;
const MAX_SEND: u64 = 1472;
const MAX_UNIX_SEND: u64 = 1024 * 1024;
const SOCK_NONBLOCK: u64 = 0o4000;

fn result(value: Result<i64, i64>) -> i64 {
    value.unwrap_or_else(|error| error)
}

/// `struct sockaddr_in`: aile (u16), port (ağ sırası), IPv4 adresi (ağ sırası), 8 bayt dolgu.
fn read_sockaddr(pointer: u64, length: u64) -> Result<([u8; 4], u16), i64> {
    if (length as usize) < SOCKADDR_LENGTH {
        return Err(EINVAL);
    }
    let bytes = process::copy_from_user(pointer, SOCKADDR_LENGTH as u64).ok_or(EFAULT)?;
    if u16::from_le_bytes([bytes[0], bytes[1]]) as u64 != AF_INET {
        return Err(EAFNOSUPPORT);
    }
    Ok(([bytes[4], bytes[5], bytes[6], bytes[7]], u16::from_be_bytes([bytes[2], bytes[3]])))
}

pub fn sys_socket(domain: u64, kind: u64) -> i64 {
    result((|| {
        let socket: Arc<dyn Handle> = match (domain, kind & 0xF) {
            (AF_UNIX, SOCK_STREAM) => UnixSocket::new(true),
            (AF_UNIX, SOCK_DGRAM) => UnixSocket::new(false),
            (AF_INET, SOCK_DGRAM) => Arc::new(UdpSocket::new()),
            (AF_INET, SOCK_STREAM) => Arc::new(TcpSocket::new()),
            (AF_UNIX | AF_INET, _) => return Err(ESOCKTNOSUPPORT),
            _ => return Err(EAFNOSUPPORT),
        };
        socket.set_status_flags(2 | if kind & SOCK_NONBLOCK != 0 { crate::files::O_NONBLOCK } else { 0 })?;
        scheduler::fd_insert(socket).map(|fd| fd as i64)
    })())
}

pub fn sys_socketpair(domain: u64, kind: u64, protocol: u64, pair: u64) -> i64 {
    result((|| {
        if domain != AF_UNIX {
            return Err(EAFNOSUPPORT);
        }
        if kind & 0xF != SOCK_STREAM || protocol != 0 {
            return Err(ESOCKTNOSUPPORT);
        }
        let (left, right) = UnixSocket::pair();
        let flags = 2 | if kind & SOCK_NONBLOCK != 0 { crate::files::O_NONBLOCK } else { 0 };
        left.set_status_flags(flags)?;
        right.set_status_flags(flags)?;
        let left_fd = scheduler::fd_insert(left)?;
        let right_fd = match scheduler::fd_insert(right) {
            Ok(fd) => fd,
            Err(error) => {
                drop(scheduler::fd_close(left_fd));
                return Err(error);
            }
        };
        let mut bytes = [0u8; 8];
        bytes[..4].copy_from_slice(&(left_fd as u32).to_le_bytes());
        bytes[4..].copy_from_slice(&(right_fd as u32).to_le_bytes());
        if process::copy_to_user(pair, &bytes).is_none() {
            drop(scheduler::fd_close(left_fd));
            drop(scheduler::fd_close(right_fd));
            return Err(EFAULT);
        }
        Ok(0)
    })())
}

fn sockaddr_family(pointer: u64, length: u64) -> Result<u16, i64> {
    if length < 2 {
        return Err(EINVAL);
    }
    let bytes = process::copy_from_user(pointer, 2).ok_or(EFAULT)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_unix_path(pointer: u64, length: u64) -> Result<String, i64> {
    if length < 3 {
        return Err(EINVAL);
    }
    let length = (length as usize).min(SOCKADDR_UN_LENGTH);
    let bytes = process::copy_from_user(pointer, length as u64).ok_or(EFAULT)?;
    if u16::from_le_bytes([bytes[0], bytes[1]]) as u64 != AF_UNIX {
        return Err(EAFNOSUPPORT);
    }
    let path = &bytes[2..];
    let end = path.iter().position(|byte| *byte == 0).unwrap_or(path.len());
    if end == 0 || end > 107 {
        return Err(EINVAL);
    }
    let path = String::from_utf8(path[..end].to_vec()).map_err(|_| EINVAL)?;
    let path = scheduler::absolute_path(&path);
    if path.len() > 107 {
        return Err(ENAMETOOLONG);
    }
    Ok(path)
}

fn write_unix_sockaddr(address: u64, address_length_pointer: u64, path: Option<&str>) -> Result<(), i64> {
    if address == 0 || path.is_none() {
        return Ok(());
    }
    let path = path.unwrap_or_default();
    let length = (2 + path.len() + 1).min(SOCKADDR_UN_LENGTH);
    let mut sockaddr = [0u8; SOCKADDR_UN_LENGTH];
    sockaddr[..2].copy_from_slice(&(AF_UNIX as u16).to_le_bytes());
    sockaddr[2..2 + path.len()].copy_from_slice(path.as_bytes());
    process::copy_to_user(address, &sockaddr[..length]).ok_or(EFAULT)?;
    if address_length_pointer != 0 {
        process::copy_to_user(address_length_pointer, &(length as u32).to_le_bytes()).ok_or(EFAULT)?;
    }
    Ok(())
}

pub fn sys_bind(fd: u64, address: u64, length: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        match sockaddr_family(address, length)? as u64 {
            AF_UNIX => handle.unix_bind(&read_unix_path(address, length)?).map(|()| 0),
            AF_INET => {
                let (_, port) = read_sockaddr(address, length)?;
                handle.bind(port).map(|()| 0)
            }
            _ => Err(EAFNOSUPPORT),
        }
    })())
}

pub fn sys_sendto(fd: u64, buffer: u64, length: u64, address: u64, address_length: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        let is_unix = handle.is_unix_socket();
        if length > if is_unix { MAX_UNIX_SEND } else { MAX_SEND } {
            return Err(crate::syscall::EMSGSIZE);
        }
        let data = process::copy_from_user(buffer, length).ok_or(EFAULT)?;
        if address == 0 {
            return handle.write(&data).map(|count| count as i64);
        }
        match sockaddr_family(address, address_length)? as u64 {
            AF_UNIX => handle.unix_send_to(&read_unix_path(address, address_length)?, &data).map(|count| count as i64),
            AF_INET => {
                let (ip, port) = read_sockaddr(address, address_length)?;
                handle.send_to(ip, port, &data).map(|count| count as i64)
            }
            _ => Err(EAFNOSUPPORT),
        }
    })())
}

pub fn sys_recvfrom(fd: u64, buffer: u64, length: u64, address: u64, address_length_pointer: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        let capacity = if handle.is_unix_socket() { 65_507 } else { 2048 };
        let mut data = alloc::vec![0u8; length.min(capacity) as usize];
        let (count, source) = match handle.unix_recv_from(&mut data) {
            Ok((count, source)) => {
                write_unix_sockaddr(address, address_length_pointer, source.as_deref())?;
                (count, None)
            }
            Err(error) if error == crate::syscall::ENOTSOCK => {
                let (count, ip, port) = handle.recv_from(&mut data)?;
                (count, Some((ip, port)))
            }
            Err(error) => return Err(error),
        };
        process::copy_to_user(buffer, &data[..count]).ok_or(EFAULT)?;
        if let Some((ip, port)) = source {
            write_sockaddr(address, address_length_pointer, ip, port)?;
        }
        Ok(count as i64)
    })())
}

pub fn sys_connect(fd: u64, address: u64, length: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        match sockaddr_family(address, length)? as u64 {
            AF_UNIX => handle.unix_connect(&read_unix_path(address, length)?).map(|()| 0),
            AF_INET => {
                let (ip, port) = read_sockaddr(address, length)?;
                handle.connect(ip, port).map(|()| 0)
            }
            _ => Err(EAFNOSUPPORT),
        }
    })())
}

pub fn sys_listen(fd: u64, backlog: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        if handle.is_unix_socket() {
            handle.unix_listen((backlog as i64).max(1) as usize)?;
        } else {
            handle.listen((backlog as i64).max(1) as usize)?;
        }
        Ok(0)
    })())
}

pub fn sys_accept(fd: u64, address: u64, address_length_pointer: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        let connection = if handle.is_unix_socket() {
            handle.unix_accept()?
        } else {
            let (connection, ip, port) = handle.accept()?;
            let new_fd = scheduler::fd_insert(connection)?;
            if let Err(error) = write_sockaddr(address, address_length_pointer, ip, port) {
                drop(scheduler::fd_close(new_fd));
                return Err(error);
            }
            return Ok(new_fd as i64);
        };
        scheduler::fd_insert(connection).map(|new_fd| new_fd as i64)
    })())
}

/// `address` boş değilse karşı tarafın adresini `struct sockaddr_in` olarak yazar.
fn write_sockaddr(address: u64, address_length_pointer: u64, ip: [u8; 4], port: u16) -> Result<(), i64> {
    if address == 0 {
        return Ok(());
    }
    let mut sockaddr = [0u8; SOCKADDR_LENGTH];
    sockaddr[..2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
    sockaddr[2..4].copy_from_slice(&port.to_be_bytes());
    sockaddr[4..8].copy_from_slice(&ip);
    process::copy_to_user(address, &sockaddr).ok_or(EFAULT)?;
    if address_length_pointer != 0 {
        process::copy_to_user(address_length_pointer, &(SOCKADDR_LENGTH as u32).to_le_bytes()).ok_or(EFAULT)?;
    }
    Ok(())
}

pub fn sys_shutdown(fd: u64, how: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        handle.shutdown(how as u32)?;
        Ok(0)
    })())
}

/// `ping(ip, sıra)`: IPv4 adresi dört bayt olarak (bellek sırasıyla) bir u32'ye paketlenmiştir. Gidiş-dönüş süresini
/// MİKROSANİYE olarak (en az 1) ya da negatif hata kodunu döndürür.
pub fn sys_ping(ip: u64, sequence: u64) -> i64 {
    result(net::ping((ip as u32).to_le_bytes(), sequence as u16).map(|micros| micros.max(1) as i64))
}

/// Bu OS'a özgü `netirq(komut)`: 0 sorgula, 1 ağ kesmesini aç, 2 kapat (kapalıyken `netd` zamanlayıcı vuruşuyla
/// yoklar). IRQ numarasını (kesme yoksa 0) döndürür.
pub fn sys_netirq(command: u64) -> i64 {
    match command {
        0 => {}
        1 => {
            crate::virtio_net::set_interrupts_enabled(true);
        }
        2 => {
            crate::virtio_net::set_interrupts_enabled(false);
        }
        _ => return EINVAL,
    }
    crate::virtio_net::irq_line().map_or(0, |line| line as i64)
}

/// `netinfo(tampon)`: 36 bayt yazar: MAC (6), IP (4), ağ geçidi (4), DHCP bayrağı (1), dolgu (1), DNS (4),
/// ağ maskesi (4), DHCP kira süresi (u32, saniye), ağ kartı IRQ numarası (u32, 0 = yok), alım kesmesi sayısı (u32).
pub fn sys_netinfo(buffer: u64) -> i64 {
    result((|| {
        let (mac, config) = net::info().ok_or(ENODEV)?;
        let mut data = [0u8; 36];
        data[..6].copy_from_slice(&mac);
        data[6..10].copy_from_slice(&config.ip);
        data[10..14].copy_from_slice(&config.gateway);
        data[14] = config.dhcp as u8;
        data[16..20].copy_from_slice(&config.dns);
        data[20..24].copy_from_slice(&config.netmask);
        data[24..28].copy_from_slice(&config.lease.to_le_bytes());
        data[28..32].copy_from_slice(&(crate::virtio_net::irq_line().unwrap_or(0) as u32).to_le_bytes());
        data[32..36].copy_from_slice(&(crate::virtio_net::interrupt_count() as u32).to_le_bytes());
        process::copy_to_user(buffer, &data).ok_or(EFAULT)?;
        Ok(0)
    })())
}

const SOL_SOCKET: u64 = 1;
const SO_RCVTIMEO: u64 = 20;

/// `setsockopt`: yalnızca `SO_RCVTIMEO` (struct timeval) işlenir; diğer seçenekler yok sayılır.
pub fn sys_setsockopt(fd: u64, level: u64, option: u64, value: u64, length: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        if level == SOL_SOCKET && option == SO_RCVTIMEO {
            if length < 16 {
                return Err(EINVAL);
            }
            let bytes = process::copy_from_user(value, 16).ok_or(EFAULT)?;
            let seconds = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            let micros = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
            let mut ticks = seconds.saturating_mul(100).saturating_add(micros / 10_000);
            if ticks == 0 && micros > 0 {
                ticks = 1;
            }
            handle.set_recv_timeout(ticks)?;
        }
        Ok(0)
    })())
}

/// `netdrop(n, tampon)`: `n` != `u64::MAX` ise TCP segmentlerinin ortalama 1/n'ini (sözde rastgele) düşürmeye başlar (0 = kapat). `tampon` boş
/// değilse 8 bayt yazar: yeniden gönderim sayısı (u32) ve düşürülen segment sayısı (u32).
/// DNS önbelleği (süreçler arası paylaşılır; kullanıcı çözümleyicisi `resolve` kullanır).
struct DnsEntry {
    name: alloc::string::String,
    ip: [u8; 4],
    expires: u64,
}

static DNS_CACHE: crate::sync::SpinLock<alloc::vec::Vec<DnsEntry>> = crate::sync::SpinLock::new(alloc::vec::Vec::new());
const DNS_CACHE_MAX: usize = 32;
const DNS_TTL_MAX: u32 = 3600;

/// `dnscache(işlem, tampon)`; tampon: ad (NUL'lu, 128 bayt) + ip (4) + ttl sn (u32). İşlem 0: ara (bulunursa ip ve kalan ttl yazılır,
/// yoksa -2), 1: ekle/güncelle (ttl 0 eklenmez; en çok 3600 sn), 2: temizle.
pub fn sys_dnscache(operation: u64, buffer: u64) -> i64 {
    let Some(mut data) = process::copy_from_user(buffer, 136) else {
        return EFAULT;
    };
    let end = data[..128].iter().position(|&byte| byte == 0).unwrap_or(128);
    let name = alloc::string::String::from_utf8_lossy(&data[..end]).to_ascii_lowercase();
    let now = crate::pit::ticks();
    let mut cache = DNS_CACHE.lock();
    cache.retain(|entry| entry.expires > now);
    match operation {
        0 => {
            let Some(entry) = cache.iter().find(|entry| entry.name == name) else {
                return -2;
            };
            data[128..132].copy_from_slice(&entry.ip);
            data[132..136].copy_from_slice(&(((entry.expires - now).div_ceil(100)) as u32).to_le_bytes());
            drop(cache);
            if process::copy_to_user(buffer, &data).is_none() { EFAULT } else { 0 }
        }
        1 => {
            let ttl = u32::from_le_bytes(data[132..136].try_into().unwrap()).min(DNS_TTL_MAX);
            if ttl == 0 || name.is_empty() {
                return 0;
            }
            let ip: [u8; 4] = data[128..132].try_into().unwrap();
            let expires = now + ttl as u64 * 100;
            cache.retain(|entry| entry.name != name);
            if cache.len() >= DNS_CACHE_MAX {
                let oldest = cache.iter().enumerate().min_by_key(|(_, entry)| entry.expires).map(|(index, _)| index).unwrap_or(0);
                cache.remove(oldest);
            }
            cache.push(DnsEntry { name, ip, expires });
            0
        }
        2 => {
            cache.clear();
            0
        }
        _ => EINVAL,
    }
}

/// `tcpstats(tampon)`: 5 adet u32: yeniden gönderim, hızlı yeniden gönderim, zaman aşımı, en büyük cwnd, son ssthresh.
pub fn sys_tcpstats(buffer: u64) -> i64 {
    let values = crate::tcp::congestion_stats();
    let mut data = [0u8; 20];
    for (index, value) in values.iter().enumerate() {
        data[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    if process::copy_to_user(buffer, &data).is_none() { EFAULT } else { 0 }
}

pub fn sys_netdrop(every: u64, buffer: u64) -> i64 {
    result((|| {
        if every != u64::MAX {
            crate::tcp::set_loss(every as u32);
        }
        if buffer != 0 {
            let (retransmits, dropped) = crate::tcp::stats();
            let mut data = [0u8; 8];
            data[..4].copy_from_slice(&retransmits.to_le_bytes());
            data[4..].copy_from_slice(&dropped.to_le_bytes());
            process::copy_to_user(buffer, &data).ok_or(EFAULT)?;
        }
        Ok(0)
    })())
}
