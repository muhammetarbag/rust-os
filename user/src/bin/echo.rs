#![no_std]
#![no_main]

use userland::{entry, print, println};

fn main(args: &[&str]) -> i32 {
    for (index, arg) in args.iter().skip(1).enumerate() {
        if index > 0 {
            print!(" ");
        }
        print!("{}", arg);
    }
    println!();
    0
}

entry!(main);
