#![no_std]
#![no_main]

use userland::{close, entry, exit, fork, meminfo, pipe, println, read, sleep, waitpid, write};

const PAGE: usize = 4096;
const PAGES: usize = 512;

// 2 MiB'lik .bss: yükleyici tüm sayfaları baştan eşler; derin kopya 512 çerçeve harcardı.
static mut BUFFER: [u8; PAGES * PAGE] = [0; PAGES * PAGE];

fn put(index: usize, value: u8) {
    unsafe { core::ptr::write_volatile((&raw mut BUFFER).cast::<u8>().add(index), value) };
}

fn get(index: usize) -> u8 {
    unsafe { core::ptr::read_volatile((&raw const BUFFER).cast::<u8>().add(index)) }
}

macro_rules! ensure {
    ($step:expr, $cond:expr) => {
        if !$cond {
            println!("cowtest: adim {} basarisiz: {}", $step, stringify!($cond));
            return $step;
        }
    };
}

fn main(_args: &[&str]) -> i32 {
    put(0, 1);
    put(100 * PAGE, 2);

    // 1) fork neredeyse bedava: yalnızca sayfa tabloları ve birkaç yığın sayfası
    let before = meminfo();
    let child = fork();
    if child == 0 {
        // meminfo sistem geneli sayar: ebeveyn kendi paylaşımlı yığın sayfalarını kopyalarken (println)
        // ölçüm penceresine denk gelmesin; ebeveyn waitpid'de bloklanana kadar bekle.
        sleep(30);
        let first = meminfo();
        put(0, 9); // tek sayfa kopyalanır
        let second = meminfo();
        let value = get(100 * PAGE); // salt okuma kopyalamaz
        let third = meminfo();
        let ok = first - second == 1 && second == third && get(0) == 9 && value == 2;
        if !ok {
            println!("cowtest(cocuk): ilk={} sonra={} okuma={} get0={} deger={}", first, second, third, get(0), value);
        }
        exit(if ok { 0 } else { 1 });
    }
    let after_fork = meminfo();
    println!("cowtest: fork {} cerceve harcadi (2 MiB'lik .bss, derin kopya >= {} harcardi)", before - after_fork, PAGES);
    ensure!(1, before - after_fork < 64); // derin kopya >= 512 çerçeve harcardı
    ensure!(2, waitpid(child as u64) == 0);

    // 2) çocuğun yazması ebeveynin sayfasını etkilemedi
    ensure!(3, get(0) == 1 && get(100 * PAGE) == 2);

    // 3) çocuk çıkınca ebeveynin sayfaları yeniden tek sahipli: yazmak çerçeve harcamaz (yalnızca yazma izni döner)
    let settled = meminfo();
    put(0, 5);
    put(100 * PAGE, 6);
    ensure!(4, meminfo() == settled);
    ensure!(5, get(0) == 5 && get(100 * PAGE) == 6);

    // 4) üç yönlü paylaşım: iki kardeş ve ebeveyn aynı sayfayı farklı yazar, kimse diğerini görmez
    let first = fork();
    if first == 0 {
        sleep(30); // kardeş ve ebeveyn yazdıktan sonra bak
        exit(if get(0) == 5 { 0 } else { 2 });
    }
    let second = fork();
    if second == 0 {
        put(0, 77);
        exit(if get(0) == 77 { 0 } else { 3 });
    }
    put(0, 88);
    ensure!(6, waitpid(second as u64) == 0);
    ensure!(7, waitpid(first as u64) == 0);
    ensure!(8, get(0) == 88);

    // 5) kernel'in kullanıcı belleğine yazması (read syscall'ı) paylaşılan sayfayı bozmamalı
    let mut fds = [0i32; 2];
    ensure!(9, pipe(&mut fds) == 0);
    ensure!(10, write(fds[1] as u64, b"KERNEL") == 6);
    put(200 * PAGE, 0);
    let reader = fork();
    if reader == 0 {
        let mut local = [0u8; 8];
        let count = read(fds[0] as u64, &mut local); // kernel, paylaşılan (COW) yığın sayfasına yazar
        exit(if count == 6 && &local[..6] == b"KERNEL" { 0 } else { 4 });
    }
    ensure!(11, waitpid(reader as u64) == 0);
    close(fds[0] as u64);
    close(fds[1] as u64);

    // 6) paylaşılan .bss sayfasına doğrudan read: çocuk kopyayı kendisi alır, ebeveyn 0 görür
    ensure!(12, pipe(&mut fds) == 0);
    ensure!(13, write(fds[1] as u64, b"KERNEL") == 6);
    let direct = fork();
    if direct == 0 {
        let target = unsafe { core::slice::from_raw_parts_mut((&raw mut BUFFER).cast::<u8>().add(300 * PAGE), 8) };
        let count = read(fds[0] as u64, target);
        exit(if count == 6 && &target[..6] == b"KERNEL" { 0 } else { 5 });
    }
    ensure!(14, waitpid(direct as u64) == 0);
    ensure!(15, get(300 * PAGE) == 0); // ebeveynin sayfası değişmedi

    println!("cowtest: tum adimlar basarili");
    0
}

entry!(main);
