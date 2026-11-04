#![no_std]
#![no_main]

use core::arch::asm;
use userland::println;

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    println!("privileged: cli calistirmayi deniyorum");
    unsafe { asm!("cli") };
    println!("buraya gelmemeliydi");
    userland::exit(1)
}
