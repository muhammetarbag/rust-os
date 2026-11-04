#![no_std]
#![no_main]

use userland::{entry, meminfo, println};

/// `free`: boş fiziksel çerçeve sayısı (4 KiB) ve MiB cinsinden karşılığı. Bellek sızıntısı testleri önce/sonra karşılaştırır.
fn main(_args: &[&str]) -> i32 {
    let frames = meminfo();
    println!("bos_cerceve={} ({} MiB)", frames, frames * 4 / 1024);
    0
}

entry!(main);
