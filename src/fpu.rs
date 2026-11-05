use core::arch::asm;

use alloc::boxed::Box;

const CR0_MP: u64 = 1 << 1;
const CR0_EM: u64 = 1 << 2;
const CR4_OSFXSR: u64 = 1 << 9;
const CR4_OSXMMEXCPT: u64 = 1 << 10;

/// `fxsave`/`fxrstor` alanı: 512 bayt, 16'ya hizalı. x87, MMX ve SSE yazmaçlarını tutar.
#[repr(C, align(16))]
#[derive(Clone)]
pub struct FpuState([u8; 512]);

static mut DEFAULT_STATE: FpuState = FpuState([0; 512]);

/// Bu çekirdekte SSE ve FPU'yu açar (CR0 ve CR4 yazmaçları işlemci başınadır).
pub fn init_cpu() {
    unsafe {
        let mut cr0: u64;
        asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
        cr0 = (cr0 & !CR0_EM) | CR0_MP;
        asm!("mov cr0, {}", in(reg) cr0, options(nomem, nostack, preserves_flags));

        let mut cr4: u64;
        asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
        cr4 |= CR4_OSFXSR | CR4_OSXMMEXCPT;
        asm!("mov cr4, {}", in(reg) cr4, options(nomem, nostack, preserves_flags));
    }
}

/// SSE'yi açar (gcc'nin ürettiği kod xmm yazmaçlarını kullanır) ve yeni görevler için
/// varsayılan FPU durumunu kaydeder.
pub fn init() {
    init_cpu();
    unsafe {
        asm!("fninit", options(nomem, nostack));
        asm!("fxsave [{}]", in(reg) &raw mut DEFAULT_STATE, options(nostack, preserves_flags));
    }
}

impl FpuState {
    pub fn new_default() -> Box<Self> {
        Box::new(unsafe { (*&raw const DEFAULT_STATE).clone() })
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Kullanıcıdan gelen 512 baytlık fxsave alanı. `fxrstor` geçersiz MXCSR'de #GP verir; ayrılmış bitler temizlenir.
    pub fn from_bytes(bytes: &[u8]) -> Box<Self> {
        let mut state = Self::new_default();
        let count = bytes.len().min(512);
        state.0[..count].copy_from_slice(&bytes[..count]);
        state.0[26] = 0; // MXCSR (bayt 24..28) yüksek 16 bit ayrılmış
        state.0[27] = 0;
        state
    }

    pub fn save(&mut self) {
        unsafe { asm!("fxsave [{}]", in(reg) self as *mut Self, options(nostack, preserves_flags)) };
    }

    pub fn restore(&self) {
        unsafe { asm!("fxrstor [{}]", in(reg) self as *const Self, options(nostack, preserves_flags)) };
    }
}
