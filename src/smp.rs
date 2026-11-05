//! Çoklu çekirdek desteği (SMP):
//! Limine ikinci ve sonraki çekirdekleri (AP) bulur ve başlatır.
//! Her CPU'nun kendi GDT'si, TSS'i (kernel yığını), IDT referansı,
//! yerel APIC'i ve PerCpu yapısı (GS tabanı) vardır.

use core::arch::asm;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use limine::mp::Cpu;

use crate::sync::SpinLock;
use crate::{boot, cpu, fpu, gdt, idt, lapic, pit, println, syscall};

pub const MAX_CPUS: usize = 8;

#[repr(C)]
pub struct PerCpu {
    pub kernel_rsp: u64,       // offset 0: syscall_entry'de kernel yığını tepesi
    pub user_rsp_scratch: u64, // offset 8: syscall_entry'de kullanıcı rsp'sini geçici saklama
    pub cpu_id: u32,           // offset 16: mantıksal CPU numarası (0, 1, ...)
    pub lapic_id: u32,         // offset 20: donanım yerel APIC kimliği
    pub current_task_id: u64,  // offset 24: bu CPU'da koşan güncel görev
    pub bkl_depth: u32,        // offset 32: BKL derinliği (0 = kilit yok, 1+ = kilitli)
}

const _: () = {
    assert!(core::mem::offset_of!(PerCpu, kernel_rsp) == 0);
    assert!(core::mem::offset_of!(PerCpu, user_rsp_scratch) == 8);
    assert!(core::mem::offset_of!(PerCpu, cpu_id) == 16);
    assert!(core::mem::offset_of!(PerCpu, lapic_id) == 20);
    assert!(core::mem::offset_of!(PerCpu, current_task_id) == 24);
    assert!(core::mem::offset_of!(PerCpu, bkl_depth) == 32);
};

pub static mut PER_CPU: [PerCpu; MAX_CPUS] = [const {
    PerCpu {
        kernel_rsp: 0,
        user_rsp_scratch: 0,
        cpu_id: 0,
        lapic_id: 0,
        current_task_id: 0,
        bkl_depth: 0,
    }
}; MAX_CPUS];

/// Limine'in başlattığı AP'lerin sayısı.
static ONLINE: AtomicU32 = AtomicU32::new(0);
/// Toplam çekirdek sayısı (BSP dahil), AP'lerin ortak nabız sayacı ve AP yerel zamanlayıcı vuruşları.
static TOTAL: AtomicU32 = AtomicU32::new(1);
static HEARTBEAT: AtomicU64 = AtomicU64::new(0);
static AP_TICKS: AtomicU64 = AtomicU64::new(0);

/// Bu CPU'nun mantıksal numarasını GS tabanından (offset 16) okur.
#[inline(always)]
pub fn current_cpu_id() -> usize {
    let id: u32;
    unsafe {
        asm!("mov {:e}, gs:[16]", out(reg) id, options(nomem, nostack, preserves_flags));
    }
    id as usize
}

/// BSP açılışında çağrılır: CPU 0 için PerCpu ve GS tabanını kurar.
pub fn init_bsp() {
    init_per_cpu(0, 0);
}

/// Verilen CPU için PerCpu yapısını hazırlar ve GS tabanlarını (MSR_GS_BASE ve MSR_KERNEL_GS_BASE) ayarlar.
pub fn init_per_cpu(cpu_id: usize, lapic_id: u32) {
    assert!(cpu_id < MAX_CPUS, "cpu_id MAX_CPUS sinirini asti");
    unsafe {
        PER_CPU[cpu_id].cpu_id = cpu_id as u32;
        PER_CPU[cpu_id].lapic_id = lapic_id;
        PER_CPU[cpu_id].kernel_rsp = 0;
        PER_CPU[cpu_id].user_rsp_scratch = 0;
        PER_CPU[cpu_id].current_task_id = 0;
        PER_CPU[cpu_id].bkl_depth = 0;

        let ptr = &raw mut PER_CPU[cpu_id] as u64;
        cpu::write_msr(cpu::MSR_GS_BASE, ptr);
        cpu::write_msr(cpu::MSR_KERNEL_GS_BASE, 0);
    }
}

/// AP'lerin alacağı sıralı mantıksal CPU numarası (1, 2, ...).
static ALLOCATED_CPU_ID: AtomicU32 = AtomicU32::new(1);

pub fn record_ap_tick(_cpu_id: usize) {
    AP_TICKS.fetch_add(1, Ordering::Relaxed);
    HEARTBEAT.fetch_add(1, Ordering::Relaxed);
}

pub fn record_heartbeat() {
    HEARTBEAT.fetch_add(1, Ordering::Relaxed);
}

pub fn ap_ticks() -> u64 {
    AP_TICKS.load(Ordering::Relaxed)
}

/// AP'nin girişi: Limine bu işlevi AP'nin kendi yığınında, 64 bit kipte, kesmeler kapalıyken çağırır.
unsafe extern "C" fn ap_main(cpu: &Cpu) -> ! {
    let cpu_id = ALLOCATED_CPU_ID.fetch_add(1, Ordering::SeqCst) as usize;
    init_per_cpu(cpu_id, cpu.lapic_id);
    gdt::init_cpu(cpu_id);
    idt::init_cpu();
    syscall::init();
    fpu::init_cpu();
    lapic::init_cpu();
    lapic::start_timer_ap();

    crate::bkl::raw_lock();
    crate::scheduler::init_ap(cpu_id);
    ONLINE.fetch_add(1, Ordering::SeqCst);
    crate::bkl::raw_unlock();
    crate::scheduler::idle_loop();
    loop {
        cpu::halt();
    }
}

/// Diğer çekirdekleri uyandırır ve (en çok 1 sn) hepsinin girdiğini bekler. Kesmeler açık olmalı (zaman için PIT).
pub fn init() {
    let Some(response) = boot::mp_response() else {
        println!("smp: Limine cok cekirdek bilgisi vermedi (tek cekirdek)");
        return;
    };
    let cpus = response.cpus();
    TOTAL.store(cpus.len() as u32, Ordering::Relaxed);
    let bsp = response.bsp_lapic_id();
    unsafe {
        PER_CPU[0].lapic_id = bsp;
    }
    let mut started = 0;
    for ap in cpus.iter().filter(|ap| ap.lapic_id != bsp) {
        ap.goto_address.write(ap_main);
        started += 1;
    }
    let start = pit::ticks();
    while ONLINE.load(Ordering::SeqCst) < started && pit::ticks() - start < 100 {
        crate::bkl::bkl_unlock();
        unsafe {
            core::arch::asm!("sti; hlt", options(nomem, nostack));
        }
        crate::bkl::bkl_lock();
    }
    println!("smp: {} cekirdek (BSP + {} ek cekirdek calisiyor)", cpus.len(), ONLINE.load(Ordering::SeqCst));
}

/// (toplam çekirdek, çalışan ek çekirdek, nabız sayacı, ap_zamanlayıcı_vuruşları)
pub fn status() -> (u32, u32, u64, u64) {
    (TOTAL.load(Ordering::Relaxed), ONLINE.load(Ordering::SeqCst), HEARTBEAT.load(Ordering::Relaxed), ap_ticks())
}

/// Çevrimiçi çalışan toplam CPU çekirdeği sayısı (1 BSP + ek çekirdekler).
#[allow(dead_code)]
pub fn online_cpus() -> u32 {
    1 + ONLINE.load(Ordering::Relaxed)
}

static TLB_LOCK: SpinLock<()> = SpinLock::new(());
static TLB_TARGET_VADDR: AtomicU64 = AtomicU64::new(0);
static TLB_ACK_COUNT: AtomicU32 = AtomicU32::new(0);

/// Bir sanal adres (veya 0 ise tüm adres alanı) için yerel TLB'yi temizler ve
/// çoklu çekirdek aktifse diğer çekirdeklere IPI gönderip hepsinin onaylamasını (ACK) bekler.
pub fn tlb_shootdown(vaddr: u64) {
    if vaddr == 0 {
        let cr3: u64;
        unsafe {
            asm!("mov {}, cr3", out(reg) cr3, options(nomem, nostack, preserves_flags));
            asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags));
        }
    } else {
        unsafe {
            asm!("invlpg [{}]", in(reg) vaddr, options(nostack, preserves_flags));
        }
    }

    let targets = ONLINE.load(Ordering::Acquire);
    if targets == 0 {
        return;
    }

    let _guard = TLB_LOCK.lock();
    TLB_TARGET_VADDR.store(vaddr, Ordering::Relaxed);
    TLB_ACK_COUNT.store(0, Ordering::Release);

    lapic::send_tlb_ipi();

    let mut spins = 0u64;
    while TLB_ACK_COUNT.load(Ordering::Acquire) < targets {
        core::hint::spin_loop();
        spins += 1;
        if spins > 5_000_000 {
            break;
        }
    }
}

/// Diğer çekirdekten gelen VECTOR_IPI_TLB kesmesini işler: TLB'yi temizler ve onay sayacını artırır.
pub fn handle_tlb_ipi() {
    let vaddr = TLB_TARGET_VADDR.load(Ordering::Relaxed);
    if vaddr == 0 {
        let cr3: u64;
        unsafe {
            asm!("mov {}, cr3", out(reg) cr3, options(nomem, nostack, preserves_flags));
            asm!("mov cr3, {}", in(reg) cr3, options(nostack, preserves_flags));
        }
    } else {
        unsafe {
            asm!("invlpg [{}]", in(reg) vaddr, options(nostack, preserves_flags));
        }
    }
    TLB_ACK_COUNT.fetch_add(1, Ordering::Release);
}
