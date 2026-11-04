use core::arch::asm;

const RFLAGS_IF: u64 = 1 << 9;

pub fn interrupts_enabled() -> bool {
    let flags: u64;
    unsafe { asm!("pushfq", "pop {}", out(reg) flags, options(nomem, preserves_flags)) };
    flags & RFLAGS_IF != 0
}

pub fn disable_interrupts() {
    unsafe { asm!("cli", options(nomem, nostack)) };
}

pub fn enable_interrupts() {
    unsafe { asm!("sti", options(nomem, nostack)) };
}

pub fn halt() {
    unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) };
}

pub fn halt_loop() -> ! {
    loop {
        halt();
    }
}

/// QEMU'daki `isa-debug-exit` aygıtına yazarak sanal makineyi kapatır; QEMU süreci
/// `(code << 1) | 1` koduyla çıkar. Aygıt yoksa (gerçek donanım) yalnızca durur.
pub fn qemu_exit(code: u8) -> ! {
    unsafe { crate::port::outb(0xF4, code) };
    halt_loop()
}

pub fn read_cr2() -> u64 {
    let value: u64;
    unsafe { asm!("mov {}, cr2", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value
}
