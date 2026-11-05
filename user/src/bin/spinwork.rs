#![no_std]
#![no_main]

use userland::{entry, getcpu, getpid, println};

fn parse_u64(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.bytes().try_fold(0u64, |value, digit| value.checked_mul(10)?.checked_add((digit - b'0') as u64))
}

/// Hesaplama-yoğun iş: CPU paralel çalıştırma testlerinde kullanılır.
/// Belirtilen sayıda iterasyon boyunca matematiksel işlem yapar ve başladığı/bittiği CPU'yu bildirir.
fn main(args: &[&str]) -> i32 {
    let mut iters = 5_000_000u64;
    if let Some(arg) = args.get(1) {
        if let Some(val) = parse_u64(arg) {
            iters = val;
        }
    }
    let pid = getpid();
    let cpu_start = getcpu().unwrap_or(99);
    println!("spinwork[{}] basladi cpu={}", pid, cpu_start);

    let mut acc = 0x12345678_9abcdef0u64;
    for i in 0..iters {
        acc = acc.wrapping_mul(6364136223846793005).wrapping_add(i ^ (pid as u64));
    }

    let cpu_end = getcpu().unwrap_or(99);
    println!("spinwork[{}] bitti cpu={} acc={:#x}", pid, cpu_end, acc);
    0
}

entry!(main);
