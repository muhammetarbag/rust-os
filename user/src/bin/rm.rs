#![no_std]
#![no_main]

use userland::{entry, println, unlink};

fn main(args: &[&str]) -> i32 {
    let mut status = 0;
    for path in args.iter().skip(1) {
        let result = unlink(path);
        if result < 0 {
            println!("rm: {}: silinemedi ({})", path, result);
            status = 1;
        }
    }
    status
}

entry!(main);
