use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::{heap, pit, println, scheduler, smp};

static STOP: AtomicBool = AtomicBool::new(false);
static COUNT_A: AtomicU64 = AtomicU64::new(0);
static COUNT_B: AtomicU64 = AtomicU64::new(0);
static SLEEP_WAKES: AtomicU64 = AtomicU64::new(0);

fn busy_a() {
    while !STOP.load(Ordering::Relaxed) {
        COUNT_A.fetch_add(1, Ordering::Relaxed);
    }
}

fn busy_b() {
    while !STOP.load(Ordering::Relaxed) {
        COUNT_B.fetch_add(1, Ordering::Relaxed);
    }
}

fn sleeper() {
    for _ in 0..3 {
        scheduler::sleep(20);
        SLEEP_WAKES.fetch_add(1, Ordering::Relaxed);
    }
}

fn wait_ticks(ticks: u64) {
    scheduler::sleep(ticks);
}

fn wait_until(limit_ticks: u64, condition: impl Fn() -> bool) {
    let start = pit::ticks();
    while !condition() {
        assert!(pit::ticks() - start < limit_ticks, "zaman asimi");
        scheduler::sleep(1);
    }
}

/// Kesmeler açıkken açılış görevinden çalıştırılan scheduler testleri. Başarısızlık panic eder.
pub fn run() {
    let heap_before = (heap::free_bytes(), heap::free_blocks());
    let baseline = scheduler::live_tasks();

    // Hiçbiri kendiliğinden vazgeçmeyen iki görev: ikisi de ilerliyorsa zamanlayıcı kesintisi çalışıyor.
    scheduler::spawn(busy_a);
    scheduler::spawn(busy_b);
    assert_eq!(scheduler::live_tasks(), baseline + 2);
    wait_ticks(50);
    let (a, b) = (COUNT_A.load(Ordering::Relaxed), COUNT_B.load(Ordering::Relaxed));
    assert!(a > 0 && b > 0, "gorevlerden biri hic calismadi: a={} b={}", a, b);
    println!("[ok] scheduler: iki yoginlik dongusu birlikte ilerledi (a={}, b={}, preemption calisiyor)", a, b);

    STOP.store(true, Ordering::Relaxed);
    wait_until(100, || scheduler::live_tasks() == baseline);
    println!("[ok] scheduler: gorevler bitince exit ile sonlandi");

    // Uyuyan görev: 3 kez 20 tick bekler; toplam süre ~60 tick olmalı.
    // Saat görev başlatılmadan okunmalı: görev başka CPU'da anında başlayıp ilk uykusuna girebilir.
    let start = pit::ticks();
    scheduler::spawn(sleeper);
    wait_until(200, || SLEEP_WAKES.load(Ordering::Relaxed) == 3);
    let elapsed = pit::ticks() - start;
    assert!((60..90).contains(&elapsed), "uyku suresi beklenmedik: {} tick", elapsed);
    println!("[ok] scheduler: sleep 3x20 tick = {} tick surdu", elapsed);

    // Bitmiş görevlerin yığınları bir sonraki zamanlama turunda serbest kalır.
    wait_until(100, || scheduler::live_tasks() == baseline);
    wait_ticks(5);
    assert_eq!((heap::free_bytes(), heap::free_blocks()), heap_before, "gorev yiginlari serbest kalmadi");
    println!("[ok] scheduler: olu gorevlerin yigini heap'e dondu");

    // Çok çekirdekte TLB shootdown IPI sınaması:
    smp::tlb_shootdown(0x1000);
    println!("[ok] smp: tlb shootdown basariyla tamamlandi");
}
