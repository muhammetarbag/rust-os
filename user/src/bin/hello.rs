#![no_std]
#![no_main]

use userland::{entry, getpid, println};

fn main(args: &[&str]) -> i32 {
    println!("merhaba kullanici alani! pid={} argc={}", getpid(), args.len());
    0
}

entry!(main);
