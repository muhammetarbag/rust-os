#![no_std]
#![no_main]

use userland::{entry, ping, println, resolve, sleep};

const TIMEOUT: i64 = -110;
const UNREACHABLE: i64 = -113;

/// `ping HOST [SAYI]` (HOST: IPv4 ya da DNS adı): ICMP yankı isteği gönderir. Süre mikrosaniye hassasiyetiyle (TSC) ölçülür.
fn main(args: &[&str]) -> i32 {
    let Some(host) = args.get(1) else {
        println!("kullanim: ping HOST [sayi]");
        return 2;
    };
    let Ok(ip) = resolve(host) else {
        println!("kullanim: ping HOST [sayi] ('{}' IPv4 adresi degil, ad da cozumlenemedi)", host);
        return 2;
    };
    let count = args.get(2).and_then(|text| text.parse::<u16>().ok()).unwrap_or(4);
    let mut replies = 0;
    for sequence in 1..=count {
        let result = ping(ip, sequence);
        if result >= 0 {
            replies += 1;
            println!("{}.{}.{}.{} yanit verdi: sira={} sure={}.{:03} ms", ip[0], ip[1], ip[2], ip[3], sequence, result / 1000, result % 1000);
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
