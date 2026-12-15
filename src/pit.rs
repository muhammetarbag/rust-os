use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::port::outb;

const PIT_CHANNEL0: u16 = 0x40;
const PIT_COMMAND: u16 = 0x43;
const PIT_FREQUENCY: u32 = 1_193_182;

static TICKS: AtomicU64 = AtomicU64::new(0);
static TICK_HZ: AtomicU32 = AtomicU32::new(100);

/// Kanal 0'ı verilen frekansta (Hz) kesme üretecek şekilde ayarlar.
pub fn init(hz: u32) {
    TICK_HZ.store(hz, Ordering::Relaxed);
    let divisor = (PIT_FREQUENCY / hz) as u16;
    unsafe {
        outb(PIT_COMMAND, 0x36); // kanal 0, önce düşük sonra yüksek bayt, mod 3
        outb(PIT_CHANNEL0, divisor as u8);
        outb(PIT_CHANNEL0, (divisor >> 8) as u8);
    }
}

pub fn ticks_per_second() -> u32 {
    TICK_HZ.load(Ordering::Relaxed)
}

pub fn tick() {
    TICKS.fetch_add(1, Ordering::Relaxed);
}

pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}
