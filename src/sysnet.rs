//! Ağ sistem çağrıları: Linux numaralı `socket`/`bind`/`sendto`/`recvfrom` (yalnızca IPv4 UDP) ve bu OS'a
//! özgü `ping` ile `netinfo`.

use alloc::sync::Arc;

use crate::net::{self, UdpSocket};
use crate::syscall::{EAFNOSUPPORT, EBADF, EFAULT, EINVAL, ENODEV, ESOCKTNOSUPPORT};
use crate::{process, scheduler};

const AF_INET: u64 = 2;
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
        if kind & 0xF != SOCK_DGRAM {
            return Err(ESOCKTNOSUPPORT);
        }
        scheduler::fd_insert(Arc::new(UdpSocket::new())).map(|fd| fd as i64)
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
        let (ip, port) = read_sockaddr(address, address_length)?;
        let data = process::copy_from_user(buffer, length).ok_or(EFAULT)?;
        handle.send_to(ip, port, &data).map(|count| count as i64)
    })())
}

pub fn sys_recvfrom(fd: u64, buffer: u64, length: u64, address: u64, address_length_pointer: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        let mut data = alloc::vec![0u8; length.min(2048) as usize];
        let (count, ip, port) = handle.recv_from(&mut data)?;
        process::copy_to_user(buffer, &data[..count]).ok_or(EFAULT)?;
        if address != 0 {
            let mut sockaddr = [0u8; SOCKADDR_LENGTH];
            sockaddr[..2].copy_from_slice(&(AF_INET as u16).to_le_bytes());
            sockaddr[2..4].copy_from_slice(&port.to_be_bytes());
            sockaddr[4..8].copy_from_slice(&ip);
            process::copy_to_user(address, &sockaddr).ok_or(EFAULT)?;
            if address_length_pointer != 0 {
                process::copy_to_user(address_length_pointer, &(SOCKADDR_LENGTH as u32).to_le_bytes()).ok_or(EFAULT)?;
            }
        }
        Ok(count as i64)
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
