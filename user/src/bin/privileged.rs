#![no_std]
#![no_main]

use core::arch::asm;
use userland::{entry, println};

fn main(_args: &[&str]) -> i32 {
    println!("privileged: cli calistirmayi deniyorum");
    unsafe { asm!("cli") };
    println!("buraya gelmemeliydi");
    1
}

entry!(main);
