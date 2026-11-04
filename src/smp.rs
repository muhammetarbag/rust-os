//! Çoklu çekirdek başlangıcı (SMP): Limine ikinci ve sonraki çekirdekleri (AP) bulur; `init` her birini bir park
//! işlevine yönlendirir. Kapsam bilinçli olarak dar: AP'ler kendi GDT/IDT'sini kurmaz, zamanlayıcı/scheduler kullanmaz ve
//! kesmeler kapalı kalır; yalnızca çalıştıklarını göstermek için bir "nabız" sayacı artırırlar. Çekirdeğin geri kalanı
//! (scheduler, kilitler, heap) hâlâ tek çekirdeklidir.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use limine::mp::Cpu;

use crate::{boot, cpu, pit, println};

/// Limine'in başlattığı AP'lerin sayısı (her biri `ap_main`e girince artırır).
static ONLINE: AtomicU32 = AtomicU32::new(0);
/// Toplam çekirdek sayısı (BSP dahil) ve AP'lerin ortak nabız sayacı.
static TOTAL: AtomicU32 = AtomicU32::new(1);
static HEARTBEAT: AtomicU64 = AtomicU64::new(0);

/// AP'nin girişi: Limine bu işlevi AP'nin kendi yığınında, 64 bit kipte, kesmeler kapalıyken çağırır.
unsafe extern "C" fn ap_main(_cpu: &Cpu) -> ! {
    ONLINE.fetch_add(1, Ordering::SeqCst);
    loop {
        HEARTBEAT.fetch_add(1, Ordering::Relaxed);
        core::hint::spin_loop();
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
    let mut started = 0;
    for ap in cpus.iter().filter(|ap| ap.lapic_id != bsp) {
        ap.goto_address.write(ap_main);
        started += 1;
    }
    let start = pit::ticks();
    while ONLINE.load(Ordering::SeqCst) < started && pit::ticks() - start < 100 {
        cpu::halt();
    }
    println!("smp: {} cekirdek (BSP + {} ek cekirdek calisiyor)", cpus.len(), ONLINE.load(Ordering::SeqCst));
}

/// (toplam çekirdek, çalışan ek çekirdek, nabız sayacı)
pub fn status() -> (u32, u32, u64) {
    (TOTAL.load(Ordering::Relaxed), ONLINE.load(Ordering::SeqCst), HEARTBEAT.load(Ordering::Relaxed))
}
