#![no_std]
#![no_main]

use userland::{entry, mkdir, println};

fn main(args: &[&str]) -> i32 {
    let mut status = 0;
    for path in args.iter().skip(1) {
        let result = mkdir(path);
        if result < 0 {
            println!("mkdir: {}: olusturulamadi ({})", path, result);
            status = 1;
        }
    }
    status
}

entry!(main);
