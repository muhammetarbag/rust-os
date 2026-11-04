#![no_std]
#![no_main]

use userland::{entry, getcwd, println};

fn main(_args: &[&str]) -> i32 {
    let mut buffer = [0u8; 256];
    let length = getcwd(&mut buffer);
    if length < 0 {
        println!("pwd: hata ({})", length);
        return 1;
    }
    println!("{}", core::str::from_utf8(&buffer[..length as usize]).unwrap_or("?"));
    0
}

entry!(main);
