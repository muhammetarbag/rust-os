#![no_std]
#![no_main]

use userland::{O_RDONLY, close, entry, open, println, read, write};

fn copy_to_stdout(fd: u64) -> bool {
    let mut buffer = [0u8; 512];
    loop {
        let count = read(fd, &mut buffer);
        if count < 0 {
            return false;
        }
        if count == 0 {
            return true;
        }
        if write(1, &buffer[..count as usize]) < 0 {
            return false;
        }
    }
}

fn main(args: &[&str]) -> i32 {
    if args.len() <= 1 {
        return if copy_to_stdout(0) { 0 } else { 1 };
    }
    let mut status = 0;
    for path in &args[1..] {
        let fd = open(path, O_RDONLY);
        if fd < 0 {
            println!("cat: {}: acilamadi ({})", path, fd);
            status = 1;
            continue;
        }
        if !copy_to_stdout(fd as u64) {
            status = 1;
        }
        close(fd as u64);
    }
    status
}

entry!(main);
