#![no_std]
#![no_main]

use userland::{O_RDONLY, close, entry, open, println, read};

const MAX_LINE: usize = 1024;

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || haystack.windows(needle.len()).any(|window| window == needle)
}

/// `fd`'yi satır satır okur ve `pattern`'i içeren satırları basar. Eşleşme sayısını döndürür.
fn search(fd: u64, pattern: &[u8]) -> u32 {
    let mut matches = 0;
    let mut line = [0u8; MAX_LINE];
    let mut length = 0;
    let mut buffer = [0u8; 512];
    loop {
        let count = read(fd, &mut buffer);
        let end_of_input = count <= 0;
        let chunk = if end_of_input { &buffer[..0] } else { &buffer[..count as usize] };
        for &byte in chunk {
            if byte == b'\n' {
                if contains(&line[..length], pattern) {
                    println!("{}", core::str::from_utf8(&line[..length]).unwrap_or("?"));
                    matches += 1;
                }
                length = 0;
            } else if length < MAX_LINE {
                line[length] = byte;
                length += 1;
            }
        }
        if end_of_input {
            if length > 0 && contains(&line[..length], pattern) {
                println!("{}", core::str::from_utf8(&line[..length]).unwrap_or("?"));
                matches += 1;
            }
            return matches;
        }
    }
}

fn main(args: &[&str]) -> i32 {
    let Some(pattern) = args.get(1) else {
        println!("kullanim: grep DESEN [DOSYA...]");
        return 2;
    };
    let mut matches = 0;
    if args.len() == 2 {
        matches += search(0, pattern.as_bytes());
    } else {
        for path in &args[2..] {
            let fd = open(path, O_RDONLY);
            if fd < 0 {
                println!("grep: {}: acilamadi ({})", path, fd);
                continue;
            }
            matches += search(fd as u64, pattern.as_bytes());
            close(fd as u64);
        }
    }
    if matches > 0 { 0 } else { 1 }
}

entry!(main);
