//! Ağ sistem çağrıları: Linux numaralı `socket`/`bind`/`sendto`/`recvfrom` (yalnızca IPv4 UDP) ve bu OS'a
//! özgü `ping` ile `netinfo`.

use alloc::sync::Arc;

use crate::net::{self, UdpSocket};
use crate::tcp::TcpSocket;
use crate::syscall::{EAFNOSUPPORT, EBADF, EFAULT, EINVAL, ENODEV, ESOCKTNOSUPPORT};
use crate::{process, scheduler};

const AF_INET: u64 = 2;
const SOCK_STREAM: u64 = 1;
const SOCK_DGRAM: u64 = 2;
const SOCKADDR_LENGTH: usize = 16;
const MAX_SEND: u64 = 1472;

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
        if domain != AF_INET {
            return Err(EAFNOSUPPORT);
        }
        match kind & 0xF {
            SOCK_DGRAM => scheduler::fd_insert(Arc::new(UdpSocket::new())).map(|fd| fd as i64),
            SOCK_STREAM => scheduler::fd_insert(Arc::new(TcpSocket::new())).map(|fd| fd as i64),
            _ => Err(ESOCKTNOSUPPORT),
        }
    })())
}

pub fn sys_bind(fd: u64, address: u64, length: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        let (_, port) = read_sockaddr(address, length)?;
        handle.bind(port)?;
        Ok(0)
    })())
}

pub fn sys_sendto(fd: u64, buffer: u64, length: u64, address: u64, address_length: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        if length > MAX_SEND {
            return Err(crate::syscall::EMSGSIZE);
        }
        let data = process::copy_from_user(buffer, length).ok_or(EFAULT)?;
        if address == 0 {
            return handle.write(&data).map(|count| count as i64); // bağlı soket (send)
        }
        let (ip, port) = read_sockaddr(address, address_length)?;
        handle.send_to(ip, port, &data).map(|count| count as i64)
    })())
}

pub fn sys_recvfrom(fd: u64, buffer: u64, length: u64, address: u64, address_length_pointer: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        let mut data = alloc::vec![0u8; length.min(2048) as usize];
        let (count, ip, port) = handle.recv_from(&mut data)?;
        process::copy_to_user(buffer, &data[..count]).ok_or(EFAULT)?;
        write_sockaddr(address, address_length_pointer, ip, port)?;
        Ok(count as i64)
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

pub fn sys_connect(fd: u64, address: u64, length: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        let (ip, port) = read_sockaddr(address, length)?;
        handle.connect(ip, port)?;
        Ok(0)
    })())
}

pub fn sys_listen(fd: u64, backlog: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        handle.listen((backlog as i64).max(1) as usize)?;
        Ok(0)
    })())
}

pub fn sys_accept(fd: u64, address: u64, address_length_pointer: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        let (connection, ip, port) = handle.accept()?;
        let new_fd = scheduler::fd_insert(connection)?;
        if let Err(error) = write_sockaddr(address, address_length_pointer, ip, port) {
            drop(scheduler::fd_close(new_fd));
            return Err(error);
        }
        Ok(new_fd as i64)
    })())
}

pub fn sys_shutdown(fd: u64, how: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        handle.shutdown(how as u32)?;
        Ok(0)
    })())
}

/// `ping(ip, sıra)`: IPv4 adresi dört bayt olarak (bellek sırasıyla) bir u32'ye paketlenmiştir. Geçen zamanlayıcı
/// vuruşu sayısını (10 ms) ya da negatif hata kodunu döndürür.
pub fn sys_ping(ip: u64, sequence: u64) -> i64 {
    result(net::ping((ip as u32).to_le_bytes(), sequence as u16).map(|ticks| ticks as i64))
}

/// `netinfo(tampon)`: 16 bayt yazar: MAC (6), kendi IP (4), ağ geçidi (4), 2 bayt dolgu.
pub fn sys_netinfo(buffer: u64) -> i64 {
    result((|| {
        let (mac, ip, gateway) = net::info().ok_or(ENODEV)?;
        let mut data = [0u8; 16];
        data[..6].copy_from_slice(&mac);
        data[6..10].copy_from_slice(&ip);
        data[10..14].copy_from_slice(&gateway);
        process::copy_to_user(buffer, &data).ok_or(EFAULT)?;
        Ok(0)
    })())
}

/// `netdrop(n, tampon)`: `n` != `u64::MAX` ise her n. TCP segmentini düşürmeye başlar (0 = kapat). `tampon` boş
/// değilse 8 bayt yazar: yeniden gönderim sayısı (u32) ve düşürülen segment sayısı (u32).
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
