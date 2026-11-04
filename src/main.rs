#![no_std]
#![no_main]

mod cpu;
mod gdt;
mod idt;
mod pic;
mod pit;
mod port;
mod serial;
mod sync;

use core::arch::asm;

const TIMER_HZ: u32 = 100;

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    serial::init();
    println!("merhaba kernel");

    gdt::init();
    idt::init();
    pic::init();
    pit::init(TIMER_HZ);
    println!("GDT, IDT, PIC ve PIT hazir");

    unsafe { asm!("int3") };
    println!("breakpoint sonrasi devam ediyoruz");

    cpu::enable_interrupts();
    while pit::ticks() < TIMER_HZ as u64 {
        cpu::halt();
    }
    println!("zamanlayici calisiyor: {} tick = 1 saniye", pit::ticks());

    cpu::halt_loop()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    cpu::disable_interrupts();
    unsafe { serial::force_unlock() };
    println!("PANIC: {}", info);
    cpu::halt_loop()
}
