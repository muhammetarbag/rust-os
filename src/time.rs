//! Duvar saati: açılışta CMOS gerçek zamanlı saati (RTC, QEMU'da ana makinenin UTC saati) okunur; sonrası PIT
//! vuruşlarıyla ilerler. Dosya zaman damgaları ve `clock_gettime(CLOCK_REALTIME)` bunu kullanır.

use core::sync::atomic::{AtomicU64, Ordering};

use crate::pit;
use crate::port::{inb, outb};

static BOOT_UNIX: AtomicU64 = AtomicU64::new(0);
/// Açılıştan beri geçen vuruşlar `BOOT_UNIX`'e eklenir; `init` anındaki vuruş sayısı çıkarılır.
static BOOT_TICKS: AtomicU64 = AtomicU64::new(0);

const CMOS_ADDRESS: u16 = 0x70;
const CMOS_DATA: u16 = 0x71;

fn cmos(register: u8) -> u8 {
    unsafe {
        outb(CMOS_ADDRESS, register);
        inb(CMOS_DATA)
    }
}

fn update_in_progress() -> bool {
    cmos(0x0A) & 0x80 != 0
}

fn bcd(value: u8) -> u64 {
    ((value >> 4) * 10 + (value & 0x0F)) as u64
}

/// Gregoryen tarihten Unix gününe (1970-01-01 = 0).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// RTC'yi okuyup duvar saatini kurar. Güncelleme sürerken okumamak için iki okuma eşleşene kadar tekrarlanır.
pub fn init() {
    let read = || {
        while update_in_progress() {}
        (cmos(0x00), cmos(0x02), cmos(0x04), cmos(0x07), cmos(0x08), cmos(0x09), cmos(0x32))
    };
    let mut values = read();
    loop {
        let again = read();
        if again == values {
            break;
        }
        values = again;
    }
    let (second, minute, hour, day, month, year, century) = values;
    let status_b = cmos(0x0B);
    let binary = status_b & 0x04 != 0;
    let convert = |value: u8| if binary { value as u64 } else { bcd(value) };
    let pm = hour & 0x80 != 0;
    let mut hours = convert(hour & 0x7F);
    if status_b & 0x02 == 0 {
        // 12 saatlik biçim
        hours %= 12;
        if pm {
            hours += 12;
        }
    }
    let century = convert(century);
    let full_year = if (19..=21).contains(&century) { century * 100 + convert(year) } else { 2000 + convert(year) };
    let days = days_from_civil(full_year as i64, convert(month) as i64, convert(day) as i64);
    let unix = days.max(0) as u64 * 86_400 + hours * 3600 + convert(minute) * 60 + convert(second);
    BOOT_UNIX.store(unix, Ordering::Relaxed);
    BOOT_TICKS.store(pit::ticks(), Ordering::Relaxed);
}

/// Şu anki Unix zamanı (saniye).
pub fn now() -> u64 {
    BOOT_UNIX.load(Ordering::Relaxed) + (pit::ticks() - BOOT_TICKS.load(Ordering::Relaxed)) / 100
}

/// Şu anki Unix zamanı ve saniyenin kesri (nanosaniye); `clock_gettime(CLOCK_REALTIME)` için.
pub fn now_with_nanos() -> (u64, u64) {
    let ticks = pit::ticks() - BOOT_TICKS.load(Ordering::Relaxed);
    (BOOT_UNIX.load(Ordering::Relaxed) + ticks / 100, (ticks % 100) * 10_000_000)
}

// ---- mikrosaniye saati (TSC) ----
// TSC açılışta, zamanlayıcı testinin 1 saniyelik beklemesi sırasında PIT'e göre ölçülür. QEMU'da (TCG) TSC sanal saati izler.

static TSC_PER_MICRO: AtomicU64 = AtomicU64::new(0);

pub fn rdtsc() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// `tsc_delta` TSC adımı `ticks` PIT vuruşunda (100 Hz) geçtiyse, mikrosaniye başına adım sayısını kurar.
pub fn set_tsc_rate(tsc_delta: u64, ticks: u64) {
    let micros = ticks.max(1) * 10_000;
    TSC_PER_MICRO.store((tsc_delta / micros).max(1), Ordering::Relaxed);
}

/// Açılıştan beri geçen mikrosaniye (TSC; kalibrasyondan önce PIT vuruşundan türetilen kaba değer).
pub fn micros() -> u64 {
    match TSC_PER_MICRO.load(Ordering::Relaxed) {
        0 => pit::ticks() * 10_000,
        rate => rdtsc() / rate,
    }
}
