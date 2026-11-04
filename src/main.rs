#![no_std]
#![no_main]

extern crate alloc;

mod boot;
mod cpu;
mod elf;
mod gdt;
mod heap;
mod idt;
mod initrd;
mod memtest;
mod pic;
mod pit;
mod pmm;
mod port;
mod process;
mod schedtest;
mod scheduler;
mod serial;
mod sync;
mod syscall;
mod usertest;
mod vmm;

use core::arch::asm;

const TIMER_HZ: u32 = 100;

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    serial::init();
    println!("merhaba kernel");

    gdt::init();
    syscall::init();
    idt::init();
    pic::init();
    pit::init(TIMER_HZ);
    println!("GDT, IDT, PIC ve PIT hazir");

    unsafe { asm!("int3") };
    println!("breakpoint sonrasi devam ediyoruz");

    boot::init();
    println!("HHDM ofseti: {:#x}", boot::hhdm_offset());
    pmm::init();
    vmm::init();
    heap::init();
    println!(
        "bellek: {} MiB bos / {} MiB toplam frame alani, heap {} KiB",
        pmm::free_frames() * pmm::FRAME_SIZE as usize / (1024 * 1024),
        pmm::total_frames() * pmm::FRAME_SIZE as usize / (1024 * 1024),
        heap::HEAP_SIZE / 1024
    );
    memtest::run();

    scheduler::init();
    cpu::enable_interrupts();
    while pit::ticks() < TIMER_HZ as u64 {
        cpu::halt();
    }
    println!("zamanlayici calisiyor: {} tick = 1 saniye", pit::ticks());

    schedtest::run();
    usertest::run();

    cpu::halt_loop()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    cpu::disable_interrupts();
    unsafe { serial::force_unlock() };
    println!("PANIC: {}", info);
    cpu::halt_loop()
}
