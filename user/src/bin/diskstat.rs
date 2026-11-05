#![no_std]
#![no_main]

use userland::{diskirq, diskstat, dirty_blocks, entry, println};

/// `diskstat [reset|off|on|clear|poll|irq|wthrough|wback|sync]` (`wthrough`: yazma-geçişli, `wback`: geri yazmalı kip, `sync`: kirli blokları şimdi yaz): ext2 blok önbelleğini denetler (`poll`: disk beklemesini meşgul bekleyişe zorlar, `irq`: kesmeye döner) ve sayaçları yazar:
/// disk_okuma/disk_yazma (aygıta giden istekler), onbellek_isabet/onbellek_kacirma. Komut sayaçları yazmadan ÖNCE uygular
/// ama yazılan değerler komuttan önceki durumdur (sıfırlamadan önce okumak için).
fn main(args: &[&str]) -> i32 {
    let command = match args.get(1).copied() {
        None => 0,
        Some("reset") => 1,
        Some("off") => 2,
        Some("on") => 3,
        Some("clear") => 4,
        Some("poll") => 5,
        Some("irq") => 6,
        Some("wthrough") => 7,
        Some("wback") => 8,
        Some("sync") => 9,
        Some(_) => {
            println!("kullanim: diskstat [reset|off|on|clear|poll|irq|wthrough|wback|sync]");
            return 2;
        }
    };
    match diskstat(command) {
        Some([reads, writes, hits, misses]) => {
            println!("disk_okuma={} disk_yazma={} onbellek_isabet={} onbellek_kacirma={}", reads, writes, hits, misses);
            println!("disk_kesme={} kirli_blok={}", diskirq(), dirty_blocks());
            0
        }
        None => {
            println!("diskstat: basarisiz");
            1
        }
    }
}

entry!(main);
