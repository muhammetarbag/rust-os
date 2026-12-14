//! Yerel APIC (Local APIC) sürücüsü: x86_64 işlemci başına kesme denetleyicisi.
//! Her CPU çekirdeğinin kendi LAPIC'i vardır.
//! - SVR (0xF0): Yazılımsal etkinleştirme (bit 8) ve sahte (spurious) kesme vektörü (0xFF).
//! - TPR (0x80): Görev önceliği (tüm kesmeleri kabul etmek için 0).
//! - EOI (0xB0): Kesme sonu bildirimi.
//! - LVT Timer (0x320), Timer Initial Count (0x380), Timer Divide (0x3E0): İşlemci başına zamanlayıcı.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::{boot, cpu, pit, println, vmm};

pub const VECTOR_LAPIC_TIMER: u8 = 48;
pub const VECTOR_IPI_RESCHED: u8 = 49;
pub const VECTOR_SPURIOUS: u8 = 255;

const REG_TPR: usize = 0x0080;
const REG_EOI: usize = 0x00B0;
const REG_SVR: usize = 0x00F0;
const REG_ICR_LOW: usize = 0x0300;
const REG_ICR_HIGH: usize = 0x0310;
const REG_LVT_TIMER: usize = 0x0320;
const REG_TIMER_INIT: usize = 0x0380;
const REG_TIMER_CURR: usize = 0x0390;
const REG_TIMER_DIV: usize = 0x03E0;
const IPI_DELIVERY_SPINS: u32 = 1_000_000;

// LVT Timer bitleri:
const TIMER_MASKED: u32 = 1 << 16;
const TIMER_PERIODIC: u32 = 1 << 17;

static LAPIC_VIRT: AtomicU64 = AtomicU64::new(0);
static TIMER_TICKS_10MS: AtomicU32 = AtomicU32::new(0);
static TIMER_ENABLED: AtomicBool = AtomicBool::new(false);

#[inline(always)]
unsafe fn read(offset: usize) -> u32 {
    let base = LAPIC_VIRT.load(Ordering::Relaxed);
    unsafe { core::ptr::read_volatile((base + offset as u64) as *const u32) }
}

#[inline(always)]
unsafe fn write(offset: usize, val: u32) {
    let base = LAPIC_VIRT.load(Ordering::Relaxed);
    unsafe { core::ptr::write_volatile((base + offset as u64) as *mut u32, val) };
}

/// BSP açılışında çağrılır: LAPIC MMIO sayfasını adres alanına eşler.
pub fn init() {
    let msr = cpu::read_msr(cpu::MSR_APIC_BASE);
    assert!(msr & (1 << 11) != 0, "LAPIC donanim tarafindan etkinlestirilmemis");
    let phys = msr & 0x000F_FFFF_FFFF_F000;
    let virt = boot::phys_to_virt(phys) as u64;

    if vmm::translate(virt).is_none() {
        vmm::map(virt, phys, vmm::PRESENT | vmm::WRITABLE | vmm::NO_EXECUTE)
            .expect("LAPIC sayfasi eslenemedi");
    }
    LAPIC_VIRT.store(virt, Ordering::Release);
    init_cpu();
    println!("lapic: hazir (fiziksel {:#x}, sanal {:#x})", phys, virt);
}

/// Bu CPU'nun yerel APIC'ini etkinleştirir (SVR ve TPR).
pub fn init_cpu() {
    unsafe {
        // Spurious vektörü 255 (0xFF), bit 8 = 1 (APIC yazılımsal etkin)
        write(REG_SVR, 0x100 | (VECTOR_SPURIOUS as u32));
        // TPR = 0: Tüm kesme önceliklerini kabul et
        write(REG_TPR, 0);
    }
}

/// Kesme sonu bildirimi (EOI).
#[inline(always)]
pub fn eoi() {
    unsafe {
        write(REG_EOI, 0);
    }
}

/// LAPIC zamanlayıcısı etkin mi?
pub fn timer_enabled() -> bool {
    TIMER_ENABLED.load(Ordering::Relaxed)
}

/// BSP'de PIT vuruşları üzerinden LAPIC zamanlayıcısını kalibre eder (10 ms = 1 vuruş).
pub fn calibrate_timer() {
    unsafe {
        // Bölücü: 16 (0b0011)
        write(REG_TIMER_DIV, 0b0011);
        // Zamanlayıcıyı maskele, tek seferlik (one-shot) kip
        write(REG_LVT_TIMER, TIMER_MASKED);
        // Maksimum sayım değeri yükle
        write(REG_TIMER_INIT, 0xFFFF_FFFF);
    }

    // PIT vuruşunun değişmesini bekle (tam 10 ms aralığı yakalamak için)
    let start = pit::ticks();
    while pit::ticks() == start {
        core::hint::spin_loop();
    }
    let t0 = unsafe { read(REG_TIMER_CURR) };
    let target = pit::ticks() + 5; // 5 vuruş = 50 ms
    while pit::ticks() < target {
        core::hint::spin_loop();
    }
    let t1 = unsafe { read(REG_TIMER_CURR) };

    let elapsed = t0.saturating_sub(t1);
    let ticks_per_10ms = (elapsed / 5).max(1000);
    TIMER_TICKS_10MS.store(ticks_per_10ms, Ordering::Release);
    println!("lapic zamanlayici: 10 ms = {} vurus", ticks_per_10ms);

    // BSP üzerinde periyodik zamanlayıcıyı başlat
    start_timer(ticks_per_10ms);
    TIMER_ENABLED.store(true, Ordering::Release);
}

fn start_timer(ticks: u32) {
    unsafe {
        write(REG_TIMER_DIV, 0b0011);
        // Periyodik kip, maskesiz, VECTOR_LAPIC_TIMER
        write(REG_LVT_TIMER, TIMER_PERIODIC | (VECTOR_LAPIC_TIMER as u32));
        write(REG_TIMER_INIT, ticks);
    }
}

/// AP çekirdeği başladığında kalibre edilmiş değeri kullanarak kendi zamanlayıcısını başlatır.
pub fn start_timer_ap() {
    let ticks = TIMER_TICKS_10MS.load(Ordering::Acquire);
    if ticks > 0 {
        start_timer(ticks);
    }
}

fn send_ipi_to(lapic_id: u32, command: u32, label: &str, current_cpu: usize, target: usize) {
    assert!(
        lapic_id <= 0xff,
        "LAPIC id cannot be addressed in xAPIC mode: {}",
        lapic_id
    );
    let mut spins = 0u32;
    while unsafe { read(REG_ICR_LOW) } & (1 << 12) != 0 {
        core::hint::spin_loop();
        spins += 1;
        if spins > IPI_DELIVERY_SPINS {
            panic!("{label} previous delivery timed out on cpu={current_cpu}");
        }
    }

    unsafe {
        write(REG_ICR_HIGH, lapic_id << 24);
        write(REG_ICR_LOW, command);
    }

    spins = 0;
    while unsafe { read(REG_ICR_LOW) } & (1 << 12) != 0 {
        core::hint::spin_loop();
        spins += 1;
        if spins > IPI_DELIVERY_SPINS {
            panic!("{label} delivery to cpu={target} timed out on cpu={current_cpu}");
        }
    }
}

/// Diğer tüm çekirdeklere (kendisi hariç) belirtilen vektörle IPI gönderir.
pub fn send_ipi_all_excluding_self(vector: u8) {
    let base = LAPIC_VIRT.load(Ordering::Relaxed);
    if base != 0 {
        let current_cpu = crate::smp::current_cpu_id();
        let online_mask = crate::smp::online_cpu_mask();
        for target in 0..crate::smp::MAX_CPUS {
            if target == current_cpu || online_mask & (1 << target) == 0 {
                continue;
            }

            let lapic_id = unsafe { crate::smp::PER_CPU[target].lapic_id };
            send_ipi_to(
                lapic_id,
                (1 << 14) | (vector as u32),
                "LAPIC IPI",
                current_cpu,
                target,
            );
        }
    }
}

/// Diğer tüm çekirdeklere (kendisi hariç) yeniden zamanlama IPI'si gönderir.
pub fn send_resched_ipi() {
    send_ipi_all_excluding_self(VECTOR_IPI_RESCHED);
}

/// `target_mask` içindeki diğer çekirdeklere TLB shootdown NMI'si gönderir.
pub fn send_tlb_ipi(target_mask: u32) {
    let base = LAPIC_VIRT.load(Ordering::Relaxed);
    if base != 0 {
        let current_cpu = crate::smp::current_cpu_id();
        for target in 0..crate::smp::MAX_CPUS {
            if target == current_cpu || target_mask & (1 << target) == 0 {
                continue;
            }
            let lapic_id = unsafe { crate::smp::PER_CPU[target].lapic_id };
            send_ipi_to(
                lapic_id,
                0b100 << 8,
                "TLB shootdown NMI",
                current_cpu,
                target,
            );
        }
    }
}
