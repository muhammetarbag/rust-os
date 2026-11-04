#![no_std]
#![no_main]

use userland::{O_RDONLY, close, entry, open, println, read, write_all};

/// `head [-n N] [DOSYA...]`: ilk N satır (varsayılan 10). Dosya yoksa stdin.
fn print_head(fd: u64, mut lines: usize) -> bool {
    let mut buffer = [0u8; 512];
    while lines > 0 {
        let count = read(fd, &mut buffer);
        if count < 0 {
            return false;
        }
        if count == 0 {
            break;
        }
        let chunk = &buffer[..count as usize];
        let mut end = chunk.len();
        for (index, &byte) in chunk.iter().enumerate() {
            if byte == b'\n' {
                lines -= 1;
                if lines == 0 {
                    end = index + 1;
                    break;
                }
            }
        }
        if write_all(1, &chunk[..end]) < 0 {
            return false;
        }
    }
    true
}

fn main(args: &[&str]) -> i32 {
    let mut lines = 10;
    let mut files = &args[1.min(args.len())..];
    if let Some(&first) = files.first() {
        if first == "-n" {
            let Some(number) = files.get(1).and_then(|text| text.parse::<usize>().ok()) else {
                println!("kullanim: head [-n N] [DOSYA...]");
                return 2;
            };
            lines = number;
            files = &files[2..];
        } else if let Some(number) = first.strip_prefix('-').and_then(|text| text.parse::<usize>().ok()) {
            lines = number;
            files = &files[1..];
        }
    }
    if files.is_empty() {
        return if print_head(0, lines) { 0 } else { 1 };
    }
    let mut status = 0;
    for (index, path) in files.iter().enumerate() {
        let fd = open(path, O_RDONLY);
        if fd < 0 {
            println!("head: {}: acilamadi ({})", path, fd);
            status = 1;
            continue;
        }
        if files.len() > 1 {
            println!("{}==> {} <==", if index > 0 { "\n" } else { "" }, path);
        }
        if !print_head(fd as u64, lines) {
            status = 1;
        }
        close(fd as u64);
    }
    status
}

entry!(main);
