#![no_std]

use core::arch::asm;
use core::cell::UnsafeCell;
use core::fmt::{self, Write};

// Numaralar Linux x86_64 ile aynıdır; 400 ve üstü bu OS'a özgüdür.
pub const SYS_READ: u64 = 0;
pub const SYS_WRITE: u64 = 1;
pub const SYS_OPEN: u64 = 2;
pub const SYS_CLOSE: u64 = 3;
pub const SYS_STAT: u64 = 4;
pub const SYS_FSTAT: u64 = 5;
pub const SYS_LSEEK: u64 = 8;
pub const SYS_PIPE: u64 = 22;
pub const SYS_DUP2: u64 = 33;
pub const SYS_GETPID: u64 = 39;
pub const SYS_FORK: u64 = 57;
pub const SYS_EXECVE: u64 = 59;
pub const SYS_EXIT: u64 = 60;
pub const SYS_WAIT4: u64 = 61;
pub const SYS_KILL: u64 = 62;
pub const SYS_GETCPU: u64 = 309;
pub const SYS_SETPGID: u64 = 109;
pub const SYS_TCSETPGRP: u64 = 402;
pub const SYS_MEMINFO: u64 = 403;
pub const SYS_PING: u64 = 404;
pub const SYS_NETINFO: u64 = 405;
pub const SYS_NETDROP: u64 = 406;
pub const SYS_DISKSTAT: u64 = 407;
pub const SYS_NETIRQ: u64 = 409;
pub const SYS_SOCKET: u64 = 41;
pub const SYS_SENDTO: u64 = 44;
pub const SYS_RECVFROM: u64 = 45;
pub const SYS_CONNECT: u64 = 42;
pub const SYS_ACCEPT: u64 = 43;
pub const SYS_SHUTDOWN: u64 = 48;
pub const SYS_BIND: u64 = 49;
pub const SYS_LISTEN: u64 = 50;
pub const SYS_SETSOCKOPT: u64 = 54;
pub const SYS_FSYNC: u64 = 74;
pub const SYS_TRUNCATE: u64 = 76;
pub const SYS_FTRUNCATE: u64 = 77;
pub const SYS_RENAME: u64 = 82;
pub const SYS_CLOCK_GETTIME: u64 = 228;
pub const SYS_UTIMENSAT: u64 = 280;
pub const SYS_GETCWD: u64 = 79;
pub const SYS_CHDIR: u64 = 80;
pub const SYS_MKDIR: u64 = 83;
pub const SYS_UNLINK: u64 = 87;
pub const SYS_READDIR: u64 = 400;
pub const SYS_SLEEP: u64 = 401;

pub const ENOENT: i64 = -2;
pub const EXDEV: i64 = -18;
pub const EPIPE: i64 = -32;
pub const ECONNRESET: i64 = -104;
pub const ECONNREFUSED: i64 = -111;
pub const ETIMEDOUT: i64 = -110;
pub const EBADF: i64 = -9;
pub const ECHILD: i64 = -10;
pub const EFAULT: i64 = -14;
pub const EEXIST: i64 = -17;
pub const EISDIR: i64 = -21;
pub const EROFS: i64 = -30;
pub const ENOTEMPTY: i64 = -39;

pub const O_RDONLY: u64 = 0;
pub const O_WRONLY: u64 = 1;
pub const O_RDWR: u64 = 2;
pub const O_CREAT: u64 = 0o100;
pub const O_TRUNC: u64 = 0o1000;
pub const O_APPEND: u64 = 0o2000;

pub const SEEK_SET: u64 = 0;
pub const SEEK_CUR: u64 = 1;
pub const SEEK_END: u64 = 2;

const MAX_PATH: usize = 256;
const MAX_ARGS: usize = 96;

/// Linux x86_64 `struct stat` (144 bayt).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Stat {
    pub dev: u64,
    pub ino: u64,
    pub nlink: u64,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub padding: u32,
    pub rdev: u64,
    pub size: i64,
    pub blksize: i64,
    pub blocks: i64,
    pub times: [i64; 6],
    pub unused: [i64; 3],
}

impl Default for Stat {
    fn default() -> Self {
        Self {
            dev: 0,
            ino: 0,
            nlink: 0,
            mode: 0,
            uid: 0,
            gid: 0,
            padding: 0,
            rdev: 0,
            size: 0,
            blksize: 0,
            blocks: 0,
            times: [0; 6],
            unused: [0; 3],
        }
    }
}

impl Stat {
    pub fn is_dir(&self) -> bool {
        self.mode & 0o170_000 == 0o040_000
    }

    pub fn is_file(&self) -> bool {
        self.mode & 0o170_000 == 0o100_000
    }
}

/// Sistem çağrısı: rax = numara; rdi, rsi, rdx, r10 = argümanlar; sonuç rax'te.
pub fn syscall4(number: u64, a: u64, b: u64, c: u64, d: u64) -> i64 {
    let result: i64;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number as i64 => result,
            in("rdi") a,
            in("rsi") b,
            in("rdx") c,
            in("r10") d,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack),
        );
    }
    result
}

pub fn syscall(number: u64, a: u64, b: u64, c: u64) -> i64 {
    syscall4(number, a, b, c, 0)
}

/// Altı argümanlı sistem çağrısı (rdi, rsi, rdx, r10, r8, r9).
pub fn syscall6(number: u64, a: u64, b: u64, c: u64, d: u64, e: u64, f: u64) -> i64 {
    let result: i64;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number as i64 => result,
            in("rdi") a,
            in("rsi") b,
            in("rdx") c,
            in("r10") d,
            in("r8") e,
            in("r9") f,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack),
        );
    }
    result
}

/// "a.b.c.d" biçimindeki IPv4 adresini ayrıştırır.
pub fn parse_ipv4(text: &str) -> Option<[u8; 4]> {
    let mut address = [0u8; 4];
    let mut parts = text.split('.');
    for byte in address.iter_mut() {
        let part = parts.next()?;
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|digit| digit.is_ascii_digit()) {
            return None;
        }
        *byte = part.parse::<u16>().ok().filter(|&value| value <= 255)? as u8;
    }
    if parts.next().is_some() { None } else { Some(address) }
}

fn sockaddr(ip: [u8; 4], port: u16) -> [u8; 16] {
    let mut address = [0u8; 16];
    address[..2].copy_from_slice(&2u16.to_le_bytes()); // AF_INET
    address[2..4].copy_from_slice(&port.to_be_bytes());
    address[4..8].copy_from_slice(&ip);
    address
}

/// Yeni bir UDP soketi (dosya tanımlayıcısı ya da negatif hata kodu).
pub fn socket_udp() -> i64 {
    syscall(SYS_SOCKET, 2, 2, 0)
}

pub fn bind_udp(fd: u64, port: u16) -> i64 {
    let address = sockaddr([0; 4], port);
    syscall(SYS_BIND, fd, address.as_ptr() as u64, address.len() as u64)
}

/// Yeni bir TCP soketi (dosya tanımlayıcısı ya da negatif hata kodu).
pub fn socket_tcp() -> i64 {
    syscall(SYS_SOCKET, 2, 1, 0)
}

pub fn bind_tcp(fd: u64, port: u16) -> i64 {
    bind_udp(fd, port) // aynı sistem çağrısı
}

pub fn listen(fd: u64, backlog: u64) -> i64 {
    syscall(SYS_LISTEN, fd, backlog, 0)
}

/// Bağlantı bekler (bloklar). Yeni bağlantının tanımlayıcısını ya da negatif hata kodunu döndürür; karşı taraf `from`'a yazılır.
pub fn accept(fd: u64, from: &mut ([u8; 4], u16)) -> i64 {
    let mut address = [0u8; 16];
    let mut length = 16u32;
    let result = syscall(SYS_ACCEPT, fd, address.as_mut_ptr() as u64, &mut length as *mut u32 as u64);
    if result >= 0 {
        *from = ([address[4], address[5], address[6], address[7]], u16::from_be_bytes([address[2], address[3]]));
    }
    result
}

/// Bağlantı kurulana (ya da reddedilene) kadar bloklar; 0 ya da negatif hata kodu (-111 = reddedildi).
pub fn connect_tcp(fd: u64, ip: [u8; 4], port: u16) -> i64 {
    let address = sockaddr(ip, port);
    syscall(SYS_CONNECT, fd, address.as_ptr() as u64, address.len() as u64)
}

/// `how`: 0 okuma, 1 yazma (FIN gönderir), 2 ikisi.
pub fn shutdown(fd: u64, how: u64) -> i64 {
    syscall(SYS_SHUTDOWN, fd, how, 0)
}

pub fn sendto_udp(fd: u64, ip: [u8; 4], port: u16, data: &[u8]) -> i64 {
    let address = sockaddr(ip, port);
    syscall6(SYS_SENDTO, fd, data.as_ptr() as u64, data.len() as u64, 0, address.as_ptr() as u64, address.len() as u64)
}

/// Bir datagram bekler (bloklar). Döndürür: alınan bayt sayısı (ya da negatif hata); gönderen `from`'a yazılır.
pub fn recvfrom_udp(fd: u64, buffer: &mut [u8], from: &mut ([u8; 4], u16)) -> i64 {
    let mut address = [0u8; 16];
    let mut length = 16u32;
    let result = syscall6(
        SYS_RECVFROM,
        fd,
        buffer.as_mut_ptr() as u64,
        buffer.len() as u64,
        0,
        address.as_mut_ptr() as u64,
        &mut length as *mut u32 as u64,
    );
    if result >= 0 {
        *from = ([address[4], address[5], address[6], address[7]], u16::from_be_bytes([address[2], address[3]]));
    }
    result
}

/// ICMP yankı isteği; geçen zamanlayıcı vuruşunu (10 ms) ya da negatif hata kodunu döndürür.
pub fn ping(ip: [u8; 4], sequence: u16) -> i64 {
    syscall(SYS_PING, u32::from_le_bytes(ip) as u64, sequence as u64, 0)
}

/// Disk istek sayaçları ve ext2 blok önbelleği denetimi. `komut`: 0 oku, 1 sayaçları sıfırla, 2 önbelleği kapat, 3 aç,
/// 4 boşalt. (disk okuma, disk yazma, önbellek isabeti, önbellek ıskalaması) sayaçlarını döndürür.
pub fn diskstat(command: u64) -> Option<[u64; 4]> {
    let mut data = [0u8; 32];
    if syscall(SYS_DISKSTAT, command, data.as_mut_ptr() as u64, 0) < 0 {
        return None;
    }
    let mut values = [0u64; 4];
    for (index, value) in values.iter_mut().enumerate() {
        *value = u64::from_le_bytes(data[index * 8..index * 8 + 8].try_into().ok()?);
    }
    Some(values)
}

/// Test düğmesi: `every` > 0 ise her `every`. TCP segmenti düşürülür (0: kapalı, `u64::MAX`: değiştirme).
/// (yeniden gönderim sayısı, düşürülen segment sayısı) döndürür.
pub fn netdrop(every: u64) -> Option<(u32, u32)> {
    let mut data = [0u8; 8];
    if syscall(SYS_NETDROP, every, data.as_mut_ptr() as u64, 0) < 0 {
        return None;
    }
    Some((u32::from_le_bytes(data[..4].try_into().ok()?), u32::from_le_bytes(data[4..].try_into().ok()?)))
}

/// Ağ yapılandırması (`netinfo`): açılışta DHCP ile öğrenilir.
pub struct NetInfo {
    pub mac: [u8; 6],
    pub ip: [u8; 4],
    pub gateway: [u8; 4],
    pub dns: [u8; 4],
    pub netmask: [u8; 4],
    pub dhcp: bool,
    /// DHCP kira süresi (saniye).
    pub lease: u32,
    /// Ağ kartının PIC IRQ numarası (0: kesme yok, yoklama) ve şimdiye dek alınan kesme sayısı.
    pub irq: u32,
    pub interrupts: u32,
}

/// Ağ yapılandırması; ağ kartı yoksa `None`.
pub fn netinfo() -> Option<NetInfo> {
    let mut data = [0u8; 36];
    if syscall(SYS_NETINFO, data.as_mut_ptr() as u64, 0, 0) < 0 {
        return None;
    }
    Some(NetInfo {
        mac: data[..6].try_into().ok()?,
        ip: data[6..10].try_into().ok()?,
        gateway: data[10..14].try_into().ok()?,
        dhcp: data[14] != 0,
        dns: data[16..20].try_into().ok()?,
        netmask: data[20..24].try_into().ok()?,
        lease: u32::from_le_bytes(data[24..28].try_into().ok()?),
        irq: u32::from_le_bytes(data[28..32].try_into().ok()?),
        interrupts: u32::from_le_bytes(data[32..36].try_into().ok()?),
    })
}

/// Ağ kartı kesmesini denetler: `komut` 0 sorgula, 1 aç, 2 kapat. IRQ numarasını (kesme yoksa 0) döndürür.
pub fn netirq(command: u64) -> i64 {
    syscall(SYS_NETIRQ, command, 0, 0)
}

/// `SO_RCVTIMEO`: bloklayan alma çağrıları `ticks` vuruştan (10 ms) sonra -11 (EAGAIN) döner; 0 = sınırsız.
pub fn set_recv_timeout(fd: u64, ticks: u64) -> i64 {
    let mut timeval = [0u8; 16];
    timeval[..8].copy_from_slice(&(ticks / 100).to_le_bytes());
    timeval[8..].copy_from_slice(&((ticks % 100) * 10_000).to_le_bytes());
    syscall6(SYS_SETSOCKOPT, fd, 1, 20, timeval.as_ptr() as u64, timeval.len() as u64, 0)
}

const DNS_PORT: u16 = 53;
const RESOLV_CONF: &str = "/tmp/resolv.conf";

/// "A.B.C.D" ya da "A.B.C.D:PORT".
pub fn parse_server(text: &str) -> Option<([u8; 4], u16)> {
    match text.split_once(':') {
        Some((ip, port)) => Some((parse_ipv4(ip)?, port.parse().ok()?)),
        None => Some((parse_ipv4(text)?, DNS_PORT)),
    }
}

/// DNS sunucusu: `/tmp/resolv.conf` içinde "nameserver A.B.C.D[:PORT]" satırı varsa o (çalışma anında değiştirilebilir),
/// yoksa DHCP'den öğrenilen.
pub fn dns_server() -> Option<([u8; 4], u16)> {
    let fd = open(RESOLV_CONF, O_RDONLY);
    if fd >= 0 {
        let mut buffer = [0u8; 256];
        let count = read(fd as u64, &mut buffer);
        close(fd as u64);
        if count > 0 {
            let text = core::str::from_utf8(&buffer[..count as usize]).unwrap_or("");
            for line in text.lines() {
                if let Some(server) = line.trim().strip_prefix("nameserver").and_then(|rest| parse_server(rest.trim())) {
                    return Some(server);
                }
            }
        }
    }
    let info = netinfo()?;
    if info.dns == [0; 4] { None } else { Some((info.dns, DNS_PORT)) }
}

fn dns_skip_name(message: &[u8], mut position: usize) -> Option<usize> {
    loop {
        let length = *message.get(position)? as usize;
        if length == 0 {
            return Some(position + 1);
        }
        if length & 0xC0 == 0xC0 {
            return Some(position + 2);
        }
        position += 1 + length;
    }
}

/// Sıkıştırma işaretçilerini izleyerek `position`'daki adı noktalı biçimde `out`a yazar; uzunluğu döndürür.
fn dns_read_name(message: &[u8], mut position: usize, out: &mut [u8; 256]) -> Option<usize> {
    let mut length = 0;
    let mut jumps = 0;
    loop {
        let label = *message.get(position)? as usize;
        if label == 0 {
            return Some(length);
        }
        if label & 0xC0 == 0xC0 {
            jumps += 1;
            if jumps > 10 {
                return None;
            }
            position = ((label & 0x3F) << 8) | *message.get(position + 1)? as usize;
            continue;
        }
        let text = message.get(position + 1..position + 1 + label)?;
        if length + label + 1 > out.len() {
            return None;
        }
        if length > 0 {
            out[length] = b'.';
            length += 1;
        }
        out[length..length + label].copy_from_slice(text);
        length += label;
        position += 1 + label;
    }
}

/// Bir DNS yanıtının işe yarar kısmı: adres (ve ömrü, sn) ya da yalnızca takma ad (CNAME) hedefi.
enum DnsAnswer {
    Address([u8; 4], u32),
    Alias([u8; 256], usize),
}

/// DNS yanıtından ilk A kaydını (ya da yalnızca takma ad kaydı varsa CNAME hedefini) çıkarır. `Err(-2)`: ad yok (NXDOMAIN ya da kayıt yok).
fn dns_parse(message: &[u8], id: u16) -> Result<DnsAnswer, i64> {
    if message.len() < 12 || u16::from_be_bytes([message[0], message[1]]) != id || message[2] & 0x80 == 0 {
        return Err(-71); // bu sorguya ait bir yanıt değil
    }
    match message[3] & 0x0F {
        0 => {}
        3 => return Err(-2),
        _ => return Err(-5),
    }
    let questions = u16::from_be_bytes([message[4], message[5]]);
    let answers = u16::from_be_bytes([message[6], message[7]]);
    let mut position = 12;
    for _ in 0..questions {
        position = dns_skip_name(message, position).ok_or(-71i64)? + 4;
    }
    let mut alias = None;
    for _ in 0..answers {
        position = dns_skip_name(message, position).ok_or(-71i64)?;
        let header = message.get(position..position + 10).ok_or(-71i64)?;
        let kind = u16::from_be_bytes([header[0], header[1]]);
        let class = u16::from_be_bytes([header[2], header[3]]);
        let ttl = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
        let length = u16::from_be_bytes([header[8], header[9]]) as usize;
        position += 10;
        if kind == 1 && class == 1 && length == 4 {
            let data = message.get(position..position + 4).ok_or(-71i64)?;
            return Ok(DnsAnswer::Address([data[0], data[1], data[2], data[3]], ttl));
        }
        if kind == 5 && class == 1 {
            let mut name = [0u8; 256];
            let name_length = dns_read_name(message, position, &mut name).ok_or(-71i64)?;
            alias = Some((name, name_length));
        }
        position += length;
    }
    match alias {
        Some((name, length)) => Ok(DnsAnswer::Alias(name, length)),
        None => Err(-2),
    }
}

/// Tek sorgu: `name` için A kaydı ister (UDP, 3 deneme x 2 sn).
fn dns_query(name: &str, server: ([u8; 4], u16)) -> Result<DnsAnswer, i64> {
    let mut query = [0u8; 300];
    let id = (getpid() as u16).wrapping_mul(31).wrapping_add(0x4D49);
    query[0..2].copy_from_slice(&id.to_be_bytes());
    query[2] = 0x01; // recursion desired
    query[5] = 1; // bir soru
    let mut length = 12;
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.is_empty() || name.len() > 253 {
        return Err(-22);
    }
    for label in name.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(-22);
        }
        query[length] = label.len() as u8;
        query[length + 1..length + 1 + label.len()].copy_from_slice(label.as_bytes());
        length += 1 + label.len();
    }
    query[length] = 0;
    query[length + 1..length + 3].copy_from_slice(&1u16.to_be_bytes()); // A
    query[length + 3..length + 5].copy_from_slice(&1u16.to_be_bytes()); // IN
    length += 5;

    let fd = socket_udp();
    if fd < 0 {
        return Err(fd);
    }
    let fd = fd as u64;
    set_recv_timeout(fd, 200);
    let mut outcome = Err(-110);
    'attempts: for _ in 0..3 {
        if sendto_udp(fd, server.0, server.1, &query[..length]) < 0 {
            outcome = Err(-113);
            break;
        }
        // Eşleşmeyen/yanlış yanıtlar yutulur, bu denemenin süresi dolana kadar beklenir
        loop {
            let mut response = [0u8; 512];
            let mut from = ([0u8; 4], 0u16);
            let count = recvfrom_udp(fd, &mut response, &mut from);
            if count == -11 {
                continue 'attempts; // zaman aşımı: yeniden dene
            }
            if count < 0 {
                outcome = Err(count);
                break 'attempts;
            }
            match dns_parse(&response[..count as usize], id) {
                Err(-71) => continue,
                result => {
                    outcome = result;
                    break 'attempts;
                }
            }
        }
    }
    close(fd);
    outcome
}

/// Belirtilen sunucudan `name` için A kaydı ister; CNAME zincirini en çok 8 adım izler. (adres, ömür sn).
/// Hatalar: -2 ad yok, -110 sunucu yanıt vermedi, -40 çok uzun/döngülü takma ad zinciri.
pub fn resolve_with_ttl(name: &str, server: ([u8; 4], u16)) -> Result<([u8; 4], u32), i64> {
    let mut current = [0u8; 256];
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.len() > 253 {
        return Err(-22);
    }
    current[..name.len()].copy_from_slice(name.as_bytes());
    let mut current_length = name.len();
    for _ in 0..=8 {
        let text = core::str::from_utf8(&current[..current_length]).map_err(|_| -22i64)?;
        match dns_query(text, server)? {
            DnsAnswer::Address(ip, ttl) => return Ok((ip, ttl)),
            DnsAnswer::Alias(target, length) => {
                current = target;
                current_length = length;
            }
        }
    }
    Err(-40)
}

/// Belirtilen sunucudan `name` için A kaydı ister (CNAME izlenir). Hatalar için `resolve_with_ttl`'e bakın.
pub fn resolve_with(name: &str, server: ([u8; 4], u16)) -> Result<[u8; 4], i64> {
    resolve_with_ttl(name, server).map(|(ip, _)| ip)
}

/// Çekirdekteki paylaşılan DNS önbelleği (`dnscache` sistem çağrısı): ad → adres, ömür dolunca silinir.
fn dnscache_call(operation: u64, name: &str, ip: [u8; 4], ttl: u32) -> Option<([u8; 4], u32)> {
    if name.len() >= 128 {
        return None;
    }
    let mut buffer = [0u8; 136];
    buffer[..name.len()].copy_from_slice(name.as_bytes());
    buffer[128..132].copy_from_slice(&ip);
    buffer[132..136].copy_from_slice(&ttl.to_le_bytes());
    if syscall(412, operation, buffer.as_mut_ptr() as u64, 0) < 0 {
        return None;
    }
    Some(([buffer[128], buffer[129], buffer[130], buffer[131]], u32::from_le_bytes([buffer[132], buffer[133], buffer[134], buffer[135]])))
}

/// Ad ya da IPv4 adresi → IPv4 adresi (ad için önce önbellek, sonra DNS sorgusu). Hatalar için `resolve_with_ttl`'e bakın; -113: DNS sunucusu yok.
pub fn resolve(name: &str) -> Result<[u8; 4], i64> {
    if let Some(ip) = parse_ipv4(name) {
        return Ok(ip);
    }
    // "1.2.3" gibi yalnızca rakam ve noktadan oluşanlar geçersiz IPv4'tür, ad değil (ana makinenin çözümleyicisi
    // bunları "1.2.0.3" diye yorumlayabilir).
    if name.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.') {
        return Err(-22);
    }
    if let Some((ip, _)) = dnscache_call(0, name, [0; 4], 0) {
        return Ok(ip);
    }
    let server = dns_server().ok_or(-113i64)?;
    let (ip, ttl) = resolve_with_ttl(name, server)?;
    dnscache_call(1, name, ip, ttl);
    Ok(ip)
}

/// Önbelleği boşaltır.
pub fn dnscache_clear() {
    dnscache_call(2, "-", [0; 4], 0);
}

/// `path`'i NUL ile bitirip bir yığın tamponuna koyar ve işaretçiyle çağırır.
fn with_cstr<R>(path: &str, f: impl FnOnce(u64) -> R) -> Option<R> {
    if path.len() >= MAX_PATH {
        return None;
    }
    let mut buffer = [0u8; MAX_PATH];
    buffer[..path.len()].copy_from_slice(path.as_bytes());
    Some(f(buffer.as_ptr() as u64))
}

pub fn read(fd: u64, buffer: &mut [u8]) -> i64 {
    syscall(SYS_READ, fd, buffer.as_mut_ptr() as u64, buffer.len() as u64)
}

pub fn write(fd: u64, buffer: &[u8]) -> i64 {
    syscall(SYS_WRITE, fd, buffer.as_ptr() as u64, buffer.len() as u64)
}

/// Tamamı yazılana kadar yazar; başarıda 0, hatada negatif hata kodu.
pub fn write_all(fd: u64, mut buffer: &[u8]) -> i64 {
    while !buffer.is_empty() {
        let count = write(fd, buffer);
        if count < 0 {
            return count;
        }
        if count == 0 {
            return -5;
        }
        buffer = &buffer[count as usize..];
    }
    0
}

pub fn open(path: &str, flags: u64) -> i64 {
    with_cstr(path, |ptr| syscall(SYS_OPEN, ptr, flags, 0)).unwrap_or(-36)
}

pub fn close(fd: u64) -> i64 {
    syscall(SYS_CLOSE, fd, 0, 0)
}

pub fn lseek(fd: u64, offset: i64, whence: u64) -> i64 {
    syscall(SYS_LSEEK, fd, offset as u64, whence)
}

pub fn fstat(fd: u64, stat: &mut Stat) -> i64 {
    syscall(SYS_FSTAT, fd, stat as *mut Stat as u64, 0)
}

pub fn stat(path: &str, stat: &mut Stat) -> i64 {
    with_cstr(path, |ptr| syscall(SYS_STAT, ptr, stat as *mut Stat as u64, 0)).unwrap_or(-36)
}

pub fn dup2(old: u64, new: u64) -> i64 {
    syscall(SYS_DUP2, old, new, 0)
}

pub fn mkdir(path: &str) -> i64 {
    with_cstr(path, |ptr| syscall(SYS_MKDIR, ptr, 0, 0)).unwrap_or(-36)
}

pub fn unlink(path: &str) -> i64 {
    with_cstr(path, |ptr| syscall(SYS_UNLINK, ptr, 0, 0)).unwrap_or(-36)
}

/// Dizin tanımlayıcısındaki `index`. girişin adını `buffer`'a yazar; uzunluğu döndürür (0 = bitti).
pub fn readdir(fd: u64, index: u64, buffer: &mut [u8]) -> i64 {
    syscall4(SYS_READDIR, fd, index, buffer.as_mut_ptr() as u64, buffer.len() as u64)
}

/// Büyük, sıfırla başlayan statik tampon (.bss). Programlar tek iş parçacıklıdır; `get` her çağrıda aynı tamponu verir.
/// Bellek ayırıcı olmadığından sort/tail/ed gibi araçlar bunu kullanır.
pub struct StaticBuf<const N: usize>(UnsafeCell<[u8; N]>);

unsafe impl<const N: usize> Sync for StaticBuf<N> {}

impl<const N: usize> StaticBuf<N> {
    pub const fn new() -> Self {
        Self(UnsafeCell::new([0; N]))
    }

    #[allow(clippy::mut_from_ref)]
    pub fn get(&'static self) -> &'static mut [u8; N] {
        unsafe { &mut *self.0.get() }
    }
}

/// İki yolu NUL'layıp (yığın tamponlarında) `f(eski_ptr, yeni_ptr)` çağırır.
fn with_two_cstr(first: &str, second: &str, f: impl FnOnce(u64, u64) -> i64) -> i64 {
    if first.len() >= MAX_PATH || second.len() >= MAX_PATH {
        return -36;
    }
    let mut a = [0u8; MAX_PATH];
    let mut b = [0u8; MAX_PATH];
    a[..first.len()].copy_from_slice(first.as_bytes());
    b[..second.len()].copy_from_slice(second.as_bytes());
    f(a.as_ptr() as u64, b.as_ptr() as u64)
}

/// Yeniden adlandırır/taşır (aynı dosya sistemi içinde; farklıysa `EXDEV` = -18).
pub fn rename(old: &str, new: &str) -> i64 {
    with_two_cstr(old, new, |a, b| syscall(SYS_RENAME, a, b, 0))
}

pub fn truncate(path: &str, size: u64) -> i64 {
    with_cstr(path, |ptr| syscall(SYS_TRUNCATE, ptr, size, 0)).unwrap_or(-36)
}

pub fn ftruncate(fd: u64, size: u64) -> i64 {
    syscall(SYS_FTRUNCATE, fd, size, 0)
}

pub fn fsync(fd: u64) -> i64 {
    syscall(SYS_FSYNC, fd, 0, 0)
}

const AT_FDCWD: u64 = -100i64 as u64;
const UTIME_OMIT: u64 = 0x3FFF_FFFE;

/// Dosyanın değişiklik zamanını şimdiye ayarlar (`touch`).
pub fn touch(path: &str) -> i64 {
    with_cstr(path, |ptr| syscall4(SYS_UTIMENSAT, AT_FDCWD, ptr, 0, 0)).unwrap_or(-36)
}

/// Dosyanın değişiklik zamanını verilen Unix saniyesine ayarlar.
pub fn set_mtime(path: &str, seconds: u64) -> i64 {
    let mut times = [0u8; 32];
    times[8..16].copy_from_slice(&UTIME_OMIT.to_le_bytes()); // erişim zamanı değişmez
    times[16..24].copy_from_slice(&seconds.to_le_bytes());
    with_cstr(path, |ptr| syscall4(SYS_UTIMENSAT, AT_FDCWD, ptr, times.as_ptr() as u64, 0)).unwrap_or(-36)
}

/// Şimdiki Unix zamanı (saniye); RTC'den kurulan duvar saati.
pub fn time_now() -> u64 {
    let mut timespec = [0u8; 16];
    syscall(SYS_CLOCK_GETTIME, 0, timespec.as_mut_ptr() as u64, 0);
    u64::from_le_bytes(timespec[..8].try_into().unwrap())
}

/// Unix saniyesinden (UTC) (yıl, ay, gün, saat, dakika, saniye).
pub fn civil_from_unix(seconds: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (seconds / 86_400) as i64;
    let rest = (seconds % 86_400) as u32;
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 { month_index + 3 } else { month_index - 9 } as u32;
    let year = year_of_era + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, day, rest / 3600, rest % 3600 / 60, rest % 60)
}

/// `dizin` + "/" + `ad` yolunu `buffer`'a kurar.
pub fn join_path<'a>(directory: &str, name: &str, buffer: &'a mut [u8; 256]) -> &'a str {
    let mut used = 0;
    let base = directory.trim_end_matches('/');
    for part in [base, "/", name] {
        let bytes = part.as_bytes();
        if used + bytes.len() <= buffer.len() {
            buffer[used..used + bytes.len()].copy_from_slice(bytes);
            used += bytes.len();
        }
    }
    core::str::from_utf8(&buffer[..used]).unwrap_or("/")
}

pub fn basename(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

pub fn is_dir(path: &str) -> bool {
    let mut info = Stat::default();
    stat(path, &mut info) == 0 && info.is_dir()
}

/// `src` dosyasını `dst`'ye kopyalar (`dst` oluşturulur/kısaltılır). 0 ya da negatif hata kodu.
pub fn copy_file(src: &str, dst: &str) -> i64 {
    let input = open(src, O_RDONLY);
    if input < 0 {
        return input;
    }
    let output = open(dst, O_WRONLY | O_CREAT | O_TRUNC);
    if output < 0 {
        close(input as u64);
        return output;
    }
    let mut buffer = [0u8; 4096];
    let mut result = 0;
    loop {
        let count = read(input as u64, &mut buffer);
        if count < 0 {
            result = count;
            break;
        }
        if count == 0 {
            break;
        }
        let written = write_all(output as u64, &buffer[..count as usize]);
        if written < 0 {
            result = written;
            break;
        }
    }
    close(input as u64);
    close(output as u64);
    result
}

/// `fd`'yi dosya sonuna kadar `buffer`'a okur; sığmazsa kalanı atar. (okunan bayt, tamamı sığdı mı); okuma hatasında negatif.
pub fn read_to_end(fd: u64, buffer: &mut [u8]) -> Result<(usize, bool), i64> {
    let mut filled = 0;
    let mut complete = true;
    loop {
        if filled == buffer.len() {
            let mut scratch = [0u8; 512];
            let count = read(fd, &mut scratch);
            if count < 0 {
                return Err(count);
            }
            if count == 0 {
                break;
            }
            complete = false;
            continue;
        }
        let count = read(fd, &mut buffer[filled..]);
        if count < 0 {
            return Err(count);
        }
        if count == 0 {
            break;
        }
        filled += count as usize;
    }
    Ok((filled, complete))
}

pub fn exit(code: i32) -> ! {
    syscall(SYS_EXIT, code as u64, 0, 0);
    loop {}
}

pub fn getpid() -> u64 {
    syscall(SYS_GETPID, 0, 0, 0) as u64
}

/// Bu sürecin şu anda çalıştığı CPU numarasını döndürür (SYS_GETCPU).
pub fn getcpu() -> Option<u32> {
    let mut cpu: u32 = 0;
    if syscall(SYS_GETCPU, &raw mut cpu as u64, 0, 0) == 0 {
        Some(cpu)
    } else {
        None
    }
}

/// Çocukta 0, ebeveynde çocuğun pid'ini döndürür.
pub fn fork() -> i64 {
    syscall(SYS_FORK, 0, 0, 0)
}

/// `path` programını `args` argümanlarıyla (args[0] program adıdır) çalıştırır. Başarılıysa dönmez.
pub fn exec(path: &str, args: &[&str]) -> i64 {
    let mut strings = [0u8; 6144];
    let mut pointers = [0u64; MAX_ARGS + 1];
    if path.len() + 1 > MAX_PATH {
        return -36;
    }
    strings[..path.len()].copy_from_slice(path.as_bytes());
    let mut used = path.len() + 1;
    for (index, arg) in args.iter().enumerate() {
        if index >= MAX_ARGS || used + arg.len() + 1 > strings.len() {
            return -7;
        }
        pointers[index] = strings.as_ptr() as u64 + used as u64;
        strings[used..used + arg.len()].copy_from_slice(arg.as_bytes());
        used += arg.len() + 1;
    }
    syscall(SYS_EXECVE, strings.as_ptr() as u64, pointers.as_ptr() as u64, 0)
}

/// Okuma ve yazma uçlarını dizinin 0. ve 1. elemanına koyar.
pub fn pipe(descriptors: &mut [i32; 2]) -> i64 {
    syscall(SYS_PIPE, descriptors.as_mut_ptr() as u64, 0, 0)
}

pub fn chdir(path: &str) -> i64 {
    with_cstr(path, |ptr| syscall(SYS_CHDIR, ptr, 0, 0)).unwrap_or(-36)
}

/// Çalışma dizinini `buffer`'a yazar ve metnin uzunluğunu (NUL hariç) döndürür; hata durumunda negatif.
pub fn getcwd(buffer: &mut [u8]) -> i64 {
    let result = syscall(SYS_GETCWD, buffer.as_mut_ptr() as u64, buffer.len() as u64, 0);
    if result > 0 { result - 1 } else { result }
}

/// `pid <= 0` ise herhangi bir çocuğu bekler. Çocuğun pid'ini ya da negatif hata kodunu döndürür;
/// çıkış kodu `status`'e `kod << 8` olarak yazılır.
pub fn wait4(pid: i64, status: &mut i32) -> i64 {
    syscall(SYS_WAIT4, pid as u64, status as *mut i32 as u64, 0)
}

pub const WUNTRACED: u64 = 2;
pub const SIGCONT: i64 = 18;

/// Ham `wait4`: (pid ya da negatif hata, durum). `WUNTRACED` ile durdurulmuş çocuklar da bildirilir;
/// durum `& 0xFF == 0x7f` ise çocuk durdurulmuştur (sinyal = `durum >> 8`), değilse çıkış kodu `(durum >> 8) & 0xFF`.
pub fn wait4_raw(pid: i64, options: u64) -> (i64, i32) {
    let mut status = 0i32;
    let result = syscall4(SYS_WAIT4, pid as u64, &mut status as *mut i32 as u64, options, 0);
    (result, status)
}

/// Verilen çocuğu bekler ve çıkış kodunu döndürür (hata durumunda negatif hata kodu).
pub fn waitpid(pid: u64) -> i64 {
    let mut status = 0;
    let result = wait4(pid as i64, &mut status);
    if result < 0 { result } else { ((status >> 8) & 0xFF) as i64 }
}

/// Boş fiziksel çerçeve (4 KiB) sayısı. Bu OS'a özgü; bellek kullanımını ölçen testler için.
pub fn meminfo() -> i64 {
    syscall(SYS_MEMINFO, 0, 0, 0)
}

/// Bloklamadan çocuğu denetler: hâlâ çalışıyorsa `None`; bittiyse (ya da artık çocuk değilse) çıkış kodu.
pub fn waitpid_nohang(pid: u64) -> Option<i64> {
    const WNOHANG: u64 = 1;
    let mut status = 0i32;
    let result = syscall(SYS_WAIT4, pid, &mut status as *mut i32 as u64, WNOHANG);
    if result == 0 {
        None
    } else if result < 0 {
        Some(0)
    } else {
        Some(((status >> 8) & 0xFF) as i64)
    }
}

/// Sinyal gönderir (pid > 0: o süreç, 0: kendi grubu, < -1: o grup). Sinyal 0 yalnızca var mı diye bakar.
pub fn kill(pid: i64, signal: i64) -> i64 {
    syscall(SYS_KILL, pid as u64, signal as u64, 0)
}

/// `pid` (0 = kendisi) sürecini `pgid` (0 = pid'in kendisi) grubuna alır.
pub fn setpgid(pid: u64, pgid: u64) -> i64 {
    syscall(SYS_SETPGID, pid, pgid, 0)
}

/// Terminalin ön plan süreç grubunu ayarlar (0 = yok); Ctrl-C yalnızca bu gruba SIGINT gönderir.
pub fn tcsetpgrp(pgid: u64) -> i64 {
    syscall(SYS_TCSETPGRP, pgid, 0, 0)
}

/// TCP tıkanıklık denetimi sayaçları: [yeniden gönderim, hızlı yeniden gönderim, zaman aşımı, en büyük cwnd, son ssthresh].
pub fn tcpstats() -> Option<[u32; 5]> {
    let mut data = [0u32; 5];
    if syscall(411, data.as_mut_ptr() as u64, 0, 0) < 0 {
        return None;
    }
    Some(data)
}

/// Diske henüz yazılmamış (önbellekte kirli) ext2 blok sayısı.
pub fn dirty_blocks() -> u64 {
    syscall(414, 0, 0, 0) as u64
}

/// `sync()`: bekleyen yazmaları diske iter.
pub fn sync() -> i64 {
    syscall(162, 0, 0, 0)
}

/// Diskten gelen kesme sayısı (virtio-blk tamamlanma bildirimleri).
pub fn diskirq() -> u64 {
    syscall(413, 0, 0, 0) as u64
}

pub fn sleep(ticks: u64) {
    syscall(SYS_SLEEP, ticks, 0, 0);
}

pub const POLLIN: i16 = 0x1;
pub const POLLOUT: i16 = 0x4;
pub const POLLERR: i16 = 0x8;
pub const POLLHUP: i16 = 0x10;
pub const POLLNVAL: i16 = 0x20;

/// `struct pollfd`
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PollFd {
    pub fd: i32,
    pub events: i16,
    pub revents: i16,
}

/// `poll`: hazır tanımlayıcı sayısı (0 = zaman aşımı) ya da negatif hata kodu. `timeout_ms < 0`: sonsuz.
pub fn poll(fds: &mut [PollFd], timeout_ms: i32) -> i64 {
    syscall(7, fds.as_mut_ptr() as u64, fds.len() as u64, timeout_ms as i64 as u64)
}

core::arch::global_asm!(
    r#"
    .section .text
    .global _start
    _start:
        mov rdi, rsp
        and rsp, -16
        call __user_start
        ud2
    "#
);

unsafe extern "Rust" {
    fn __user_main(args: &[&str]) -> i32;
}

/// `_start`'tan çağrılır: yığındaki `argc`/`argv`'yi ayrıştırıp programın `main`'ini çalıştırır.
#[unsafe(no_mangle)]
extern "C" fn __user_start(stack: *const u64) -> ! {
    let argc = unsafe { *stack } as usize;
    let argv = unsafe { stack.add(1) } as *const *const u8;
    let mut args = [""; MAX_ARGS];
    let count = argc.min(MAX_ARGS);
    for (index, slot) in args.iter_mut().enumerate().take(count) {
        let pointer = unsafe { *argv.add(index) };
        let mut length = 0;
        while unsafe { *pointer.add(length) } != 0 {
            length += 1;
        }
        *slot = core::str::from_utf8(unsafe { core::slice::from_raw_parts(pointer, length) }).unwrap_or("");
    }
    let code = unsafe { __user_main(&args[..count]) };
    exit(code)
}

/// Programın giriş noktasını bildirir: `userland::entry!(main);` ile `fn main(args: &[&str]) -> i32`.
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        #[unsafe(no_mangle)]
        pub fn __user_main(args: &[&str]) -> i32 {
            $main(args)
        }
    };
}

/// Biçimlenen metni yığın tamponunda toplar ve TEK `write` ile yazar: satırlar başka süreçlerin çıktısıyla parça parça
/// karışmaz (örneğin kabuğun "[1] 37" satırı yeni doğan çocuğun çıktısıyla bölünmez). 512 baytı aşan çıktı parça parça yazılır.
struct Stdout {
    data: [u8; 512],
    len: usize,
}

impl Stdout {
    fn flush(&mut self) {
        if self.len > 0 {
            write(1, &self.data[..self.len]);
            self.len = 0;
        }
    }
}

impl Write for Stdout {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let mut bytes = s.as_bytes();
        while !bytes.is_empty() {
            if self.len == self.data.len() {
                self.flush();
            }
            let take = bytes.len().min(self.data.len() - self.len);
            self.data[self.len..self.len + take].copy_from_slice(&bytes[..take]);
            self.len += take;
            bytes = &bytes[take..];
        }
        Ok(())
    }
}

pub fn _print(args: fmt::Arguments) {
    let mut out = Stdout { data: [0; 512], len: 0 };
    out.write_fmt(args).ok();
    out.flush();
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => ($crate::_print(format_args!($($arg)*)));
}

#[macro_export]
macro_rules! println {
    () => ($crate::print!("\n"));
    ($($arg:tt)*) => ($crate::print!("{}\n", format_args!($($arg)*)));
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("PANIC (kullanici): {}", info);
    exit(101)
}
