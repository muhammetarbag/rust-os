#![no_std]
#![no_main]

use userland::{O_RDONLY, close, entry, open, println, read};

/// Girdiyi okuyup (satır, kelime, bayt) sayılarını döndürür.
fn count(fd: u64) -> (u64, u64, u64) {
    let (mut lines, mut words, mut bytes) = (0, 0, 0);
    let mut in_word = false;
    let mut buffer = [0u8; 512];
    loop {
        let length = read(fd, &mut buffer);
        if length <= 0 {
            return (lines, words, bytes);
        }
        for &byte in &buffer[..length as usize] {
            bytes += 1;
            if byte == b'\n' {
                lines += 1;
            }
            if byte.is_ascii_whitespace() {
                in_word = false;
            } else if !in_word {
                in_word = true;
                words += 1;
            }
        }
    }
}

fn main(args: &[&str]) -> i32 {
    if args.len() <= 1 {
        let (lines, words, bytes) = count(0);
        println!("{} {} {}", lines, words, bytes);
        return 0;
    }
    let mut status = 0;
    for path in &args[1..] {
        let fd = open(path, O_RDONLY);
        if fd < 0 {
            println!("wc: {}: acilamadi ({})", path, fd);
            status = 1;
            continue;
        }
        let (lines, words, bytes) = count(fd as u64);
        close(fd as u64);
        println!("{} {} {} {}", lines, words, bytes, path);
    }
    status
}

entry!(main);
