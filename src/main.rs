#![no_std]
#![no_main]

extern crate alloc;

mod bkl;
mod blockdev;
mod boot;
mod cpu;
mod devfs;
mod dhcp;
mod elf;
mod ext2;
mod fbcon;
mod files;
mod fpu;
mod futex;
mod gdt;
mod heap;
mod idt;
mod initrd;
mod keyboard;
mod kstack;
mod lapic;
mod linux;
mod memtest;
mod net;
mod pci;
mod pic;
mod pipe;
mod poll;
mod pit;
mod pmm;
mod port;
mod process;
mod procfs;
mod ramfs;
mod schedtest;
mod scheduler;
mod serial;
mod smp;
mod signal;
mod sync;
mod syscall;
mod sysfile;
mod sysnet;
mod tarfs;
mod tcp;
mod time;
mod tty;
mod unix_sock;
mod usertest;
mod vfs;
mod virtio_net;
mod virtqueue;
mod vmm;
mod waitqueue;
mod workqueue;

use core::arch::asm;

const TIMER_HZ: u32 = 100;

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    serial::init();
    fbcon::init();
    println!("merhaba kernel");

    fpu::init();
    smp::init_bsp();
    bkl::init();
    gdt::init();
    syscall::init();
    idt::init();
    pic::init();
    pit::init(TIMER_HZ);
    serial::enable_rx_interrupt();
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
    lapic::init();

    if blockdev::init() {
        println!("disk: virtio-blk, {} MiB", blockdev::capacity_sectors().unwrap_or(0) * 512 / (1024 * 1024));
    }

    time::init();
    vfs::init();
    scheduler::init();
    vfs::mount("/proc", alloc::sync::Arc::new(procfs::ProcFs));
    net::init();
    cpu::enable_interrupts();
    let (tsc_start, tick_start) = (time::rdtsc(), pit::ticks());
    while pit::ticks() < TIMER_HZ as u64 {
        cpu::halt();
    }
    time::set_tsc_rate(time::rdtsc() - tsc_start, pit::ticks() - tick_start);
    println!("zamanlayici calisiyor: {} tick = 1 saniye", pit::ticks());
    lapic::calibrate_timer();
    smp::init();
    vfs::start_flusher();

    schedtest::run();
    workqueue::init();
    workqueue::test();
    usertest::run();

    dhcp::wait_until_done();
    println!("kabuk baslatiliyor");
    let shell = process::spawn("/bin/sh", &["sh"]).expect("kabuk baslatilamadi");
    let (_, code) = scheduler::wait(Some(shell)).expect("kabuk beklenemedi");
    if let Err(errno) = vfs::sync_all() {
        println!("kapanista disk yazilamadi (hata {})", errno);
    }
    println!("kabuk {} koduyla cikti, sistem kapatiliyor", code);
    cpu::qemu_exit(code as u8)
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    cpu::disable_interrupts();
    unsafe {
        serial::force_unlock();
        fbcon::force_unlock();
    }
    println!("PANIC: {}", info);
    cpu::halt_loop()
}
