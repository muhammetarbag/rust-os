#![no_std]
#![no_main]

use userland::{entry, parse_ipv4, ping, println, sleep};

const TIMEOUT: i64 = -110;
const UNREACHABLE: i64 = -113;

/// `ping IP [SAYI]`: ICMP yankı isteği gönderir. Süre 10 ms'lik zamanlayıcı vuruşlarıyla ölçülür.
fn main(args: &[&str]) -> i32 {
    let Some(ip) = args.get(1).and_then(|text| parse_ipv4(text)) else {
        println!("kullanim: ping A.B.C.D [sayi]");
        return 2;
    };
    let count = args.get(2).and_then(|text| text.parse::<u16>().ok()).unwrap_or(4);
    let mut replies = 0;
    for sequence in 1..=count {
        let result = ping(ip, sequence);
        if result >= 0 {
            replies += 1;
            println!("{}.{}.{}.{} yanit verdi: sira={} sure<={} ms", ip[0], ip[1], ip[2], ip[3], sequence, (result + 1) * 10);
        } else if result == TIMEOUT {
            println!("sira={}: zaman asimi", sequence);
        } else if result == UNREACHABLE {
            println!("sira={}: ulasilamiyor (ARP yaniti yok)", sequence);
        } else {
            println!("sira={}: hata {}", sequence, result);
        }
        if sequence != count {
            sleep(50);
        }
    }
    println!("{} gonderildi, {} yanit alindi", count, replies);
    if replies > 0 { 0 } else { 1 }
}

entry!(main);
