#![no_std]
#![no_main]

use userland::{bind_udp, entry, println, recvfrom_udp, sendto_udp, socket_udp};

/// `udpecho PORT`: gelen her UDP datagramı göndericisine geri yollar. "cik" metni gelirse sonlanır.
fn main(args: &[&str]) -> i32 {
    let Some(port) = args.get(1).and_then(|text| text.parse::<u16>().ok()) else {
        println!("kullanim: udpecho PORT");
        return 2;
    };
    let fd = socket_udp();
    if fd < 0 {
        println!("udpecho: soket acilamadi ({})", fd);
        return 1;
    }
    let result = bind_udp(fd as u64, port);
    if result < 0 {
        println!("udpecho: bind basarisiz ({})", result);
        return 1;
    }
    println!("udpecho: {} numarali portu dinliyorum", port);
    let mut buffer = [0u8; 1500];
    loop {
        let mut from = ([0u8; 4], 0u16);
        let count = recvfrom_udp(fd as u64, &mut buffer, &mut from);
        if count < 0 {
            println!("udpecho: alma hatasi {}", count);
            return 1;
        }
        let data = &buffer[..count as usize];
        println!("udpecho: {} bayt, {}.{}.{}.{}:{}", count, from.0[0], from.0[1], from.0[2], from.0[3], from.1);
        sendto_udp(fd as u64, from.0, from.1, data);
        if data == b"cik" {
            return 0;
        }
    }
}

entry!(main);
