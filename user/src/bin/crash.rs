#![no_std]
#![no_main]

use userland::println;

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    println!("crash: null isaretciyi okuyorum");
    let value = unsafe { core::ptr::read_volatile(core::ptr::null::<u8>()) };
    println!("buraya gelmemeliydi: {}", value);
    userland::exit(1)
}
