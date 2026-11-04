#![no_std]
#![no_main]

mod serial;
mod sync;

use core::arch::asm;

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    serial::init();
    println!("merhaba kernel");
    println!("1 + 1 = {}, 255 = {:#x}", 1 + 1, 255);
    halt_loop()
}

fn halt_loop() -> ! {
    loop {
        unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) };
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    unsafe { serial::force_unlock() };
    println!("PANIC: {}", info);
    halt_loop()
}
