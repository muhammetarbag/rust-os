#![no_std]
#![no_main]

use userland::{entry, netdrop, println};

/// `netdrop [N]`: N verilirse TCP segmentlerinin ortalama 1/N'ini (sözde rastgele) düşürmeye başlar (0 = kapat); sonra sayaçları yazar.
/// Yeniden gönderim mantığını sınamak için kullanılır.
fn main(args: &[&str]) -> i32 {
    let every = match args.get(1) {
        Some(text) => match text.parse::<u64>() {
            Ok(value) => value,
            Err(_) => {
                println!("kullanim: netdrop [N]");
                return 2;
            }
        },
        None => u64::MAX,
    };
    match netdrop(every) {
        Some((retransmits, dropped)) => {
            println!("yeniden_gonderim={} dusurulen={}", retransmits, dropped);
            0
        }
        None => {
            println!("netdrop: basarisiz");
            1
        }
    }
}

entry!(main);
