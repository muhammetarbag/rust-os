#![no_std]
#![no_main]

use userland::{O_CREAT, O_TRUNC, O_WRONLY, close, entry, exit, fork, open, println, syscall, waitpid_nohang, write_all};

const CHUNK: usize = 4096;

/// Monotonik saat (ms, 10 ms çözünürlük): `clock_gettime(CLOCK_MONOTONIC)`.
fn monotonic_ms() -> u64 {
    let mut spec = [0u64; 2];
    syscall(228, 1, spec.as_mut_ptr() as u64, 0);
    spec[0] * 1000 + spec[1] / 1_000_000
}

/// `iowork [KiB]`: bir çocuk `/data/iowork.bin`e yazarken (disk G/Ç'si) ebeveyn yalnızca sayar. Ebeveynin, hiç G/Ç yokken ölçülen
/// sayma hızına göre aldığı CPU payını yazar. Disk beklemesi uyuyorsa (kesme tabanlı) ebeveyn payın çoğunu alır; yoklamalı
/// (meşgul bekleyen) sürücüde yarısını bile zor alır.
fn main(args: &[&str]) -> i32 {
    let kib: usize = args.get(1).and_then(|text| text.parse().ok()).unwrap_or(1024);

    // 1) Kalibrasyon: 200 ms boyunca tek başına say
    // Ölçüm döngüsüyle AYNI yük: her parçada bir `waitpid_nohang` (çocuğu olmayan sürece bakmak hemen döner); saat 100 parçada bir okunur
    let start = monotonic_ms();
    let mut idle_count = 0u64;
    while monotonic_ms() - start < 300 {
        for _ in 0..100 {
            for _ in 0..1000 {
                idle_count += 1;
            }
            let _ = waitpid_nohang(u64::MAX);
        }
    }
    let idle_rate = idle_count as f64 / (monotonic_ms() - start).max(1) as f64;

    // 2) Çocuk disk yazar, ebeveyn sayar
    let child = fork();
    if child == 0 {
        let fd = open("/data/iowork.bin", O_WRONLY | O_CREAT | O_TRUNC);
        if fd < 0 {
            exit(1);
        }
        let block = [0x5Au8; CHUNK];
        for _ in 0..kib / 4 {
            if write_all(fd as u64, &block) < 0 {
                exit(2);
            }
        }
        close(fd as u64);
        exit(0);
    }
    let started = monotonic_ms();
    let mut count = 0u64;
    let code = loop {
        for _ in 0..1000 {
            count += 1;
        }
        if let Some(code) = waitpid_nohang(child as u64) {
            break code;
        }
    };
    let elapsed = (monotonic_ms() - started).max(1);
    let share = count as f64 / (idle_rate * elapsed as f64) * 100.0;
    println!("iowork: cocuk cikis={} sure={} ms cpu_payi={}%", code, elapsed, share as u64);
    0
}

entry!(main);
