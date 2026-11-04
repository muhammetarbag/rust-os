#![no_std]
#![no_main]

use userland::{entry, println};

fn main(_args: &[&str]) -> i32 {
    println!("crash: null isaretciyi okuyorum");
    let value = unsafe { core::ptr::read_volatile(core::ptr::null::<u8>()) };
    println!("buraya gelmemeliydi: {}", value);
    1
}

entry!(main);
