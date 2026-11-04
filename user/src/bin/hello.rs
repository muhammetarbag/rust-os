#![no_std]
#![no_main]

use userland::{exit, getpid, println};

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    println!("merhaba kullanici alani! pid={}", getpid());
    exit(0)
}
