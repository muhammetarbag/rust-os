//! Büyük Çekirdek Kilidi (BKL - Big Kernel Lock):
//! Çekirdek kipine giriş ve çıkışları tek bir kilit altında toplar.
//! Kullanıcı alanı (Ring 3) kilitsiz ve tam paralel çalışır;
//! çekirdeğe girildiğinde (syscall, istisna, kesme) kilit alınır.
//! Görev başına (per-task) derinlik tutulur ve bağlam değişiminde (schedule)
//! kilit otomatik olarak serbest bırakılıp geri alınır (Linux 2.6 stili BKL).

use core::sync::atomic::{AtomicU32, Ordering};

use crate::smp;

pub struct BigKernelLock {
    owner: AtomicU32, // 0 = boş, cpu_id + 1 = sahibi olan CPU
}

impl BigKernelLock {
    pub const fn new() -> Self {
        Self {
            owner: AtomicU32::new(0),
        }
    }

    #[inline]
    pub fn raw_lock(&self) {
        self.raw_lock_tagged("default");
    }

    pub fn raw_lock_tagged(&self, tag: &'static str) {
        let cpu_key = (smp::current_cpu_id() as u32) + 1;
        let mut spins = 0u64;
        while self.owner.compare_exchange_weak(0, cpu_key, Ordering::Acquire, Ordering::Relaxed).is_err() {
            while self.owner.load(Ordering::Relaxed) != 0 {
                core::hint::spin_loop();
                spins += 1;
                if spins > 50_000_000 {
                    panic!("BKL raw_lock ({tag}) DEADLOCK: cpu_key={}, owner={}", cpu_key, self.owner.load(Ordering::Relaxed));
                }
            }
        }
    }

    #[inline]
    pub fn raw_unlock(&self) {
        self.raw_unlock_tagged("default");
    }

    pub fn raw_unlock_tagged(&self, tag: &'static str) {
        let cpu_key = (smp::current_cpu_id() as u32) + 1;
        let current_owner = self.owner.load(Ordering::Relaxed);
        #[cfg(debug_assertions)]
        {
            if current_owner != cpu_key {
                panic!("BKL raw_unlock ({tag}) sahibi olmayan CPU: cpu_key={}, owner={}", cpu_key, current_owner);
            }
        }
        self.owner.store(0, Ordering::Release);
    }

    #[allow(dead_code)]
    #[inline]
    pub fn is_locked_by_current_cpu(&self) -> bool {
        let cpu_key = (smp::current_cpu_id() as u32) + 1;
        self.owner.load(Ordering::Relaxed) == cpu_key
    }
}

pub static BKL: BigKernelLock = BigKernelLock::new();

/// BSP açılışında çağrılır: CPU 0 için kilidi ilk kez alır.
pub fn init() {
    BKL.raw_lock();
    unsafe {
        smp::PER_CPU[0].bkl_depth = 1;
    }
}

#[inline]
pub fn raw_lock() {
    BKL.raw_lock();
}

#[unsafe(no_mangle)]
pub extern "C" fn bkl_raw_lock() {
    BKL.raw_lock_tagged("user_start");
}

#[inline]
pub fn raw_unlock() {
    BKL.raw_unlock();
}

#[unsafe(no_mangle)]
pub extern "C" fn bkl_lock() {
    let cpu_id = smp::current_cpu_id();
    let d = unsafe { smp::PER_CPU[cpu_id].bkl_depth };
    if d == 0 {
        BKL.raw_lock_tagged("bkl_lock");
    }
    unsafe {
        smp::PER_CPU[cpu_id].bkl_depth = d + 1;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bkl_unlock() {
    let cpu_id = smp::current_cpu_id();
    let d = unsafe { smp::PER_CPU[cpu_id].bkl_depth };
    #[cfg(debug_assertions)]
    if d == 0 {
        panic!("bkl_unlock underflow cpu_id={}", cpu_id);
    }
    if d == 1 {
        unsafe {
            smp::PER_CPU[cpu_id].bkl_depth = 0;
        }
        BKL.raw_unlock_tagged("bkl_unlock");
    } else {
        unsafe {
            smp::PER_CPU[cpu_id].bkl_depth = d - 1;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn bkl_unlock_syscall() {
    bkl_unlock();
}

#[unsafe(no_mangle)]
pub extern "C" fn bkl_unlock_isr() {
    bkl_unlock();
}

#[unsafe(no_mangle)]
pub extern "C" fn bkl_unlock_signal() {
    bkl_unlock();
}
