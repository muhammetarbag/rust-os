#![no_std]
#![no_main]

use userland::{entry, parse_ipv4, print, println, recvfrom_udp, sendto_udp, socket_udp};

/// `udpsend IP PORT METIN...`: metni UDP ile gönderir, bir yanıt gelirse yazdırır (yanıt gelmezse bekler).
fn main(args: &[&str]) -> i32 {
    let (Some(ip), Some(port)) = (args.get(1).and_then(|text| parse_ipv4(text)), args.get(2).and_then(|text| text.parse::<u16>().ok())) else {
        println!("kullanim: udpsend A.B.C.D PORT metin...");
        return 2;
    };
    // Metin kelimelerini tek boşlukla birleştir
    let mut message = [0u8; 512];
    let mut length = 0;
    for (index, word) in args[3.min(args.len())..].iter().enumerate() {
        if index > 0 && length < message.len() {
            message[length] = b' ';
            length += 1;
        }
        let take = word.len().min(message.len() - length);
        message[length..length + take].copy_from_slice(&word.as_bytes()[..take]);
        length += take;
    }

    let fd = socket_udp();
    if fd < 0 {
        println!("udpsend: soket acilamadi ({})", fd);
        return 1;
    }
    let sent = sendto_udp(fd as u64, ip, port, &message[..length]);
    if sent < 0 {
        println!("udpsend: gonderilemedi ({})", sent);
        return 1;
    }
    let mut reply = [0u8; 1500];
    let mut from = ([0u8; 4], 0u16);
    let count = recvfrom_udp(fd as u64, &mut reply, &mut from);
    if count < 0 {
        println!("udpsend: yanit alinamadi ({})", count);
        return 1;
    }
    print!("yanit {}.{}.{}.{}:{} -> ", from.0[0], from.0[1], from.0[2], from.0[3], from.1);
    println!("{}", core::str::from_utf8(&reply[..count as usize]).unwrap_or("?"));
    0
}

entry!(main);
