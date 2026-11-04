#![no_std]
#![no_main]

use userland::{O_CREAT, O_WRONLY, close, entry, ftruncate, open, println};

fn parse_size(text: &str) -> Option<u64> {
    let (digits, multiplier) = match text.as_bytes().last()? {
        b'K' | b'k' => (&text[..text.len() - 1], 1024),
        b'M' | b'm' => (&text[..text.len() - 1], 1024 * 1024),
        _ => (text, 1),
    };
    digits.parse::<u64>().ok()?.checked_mul(multiplier)
}

/// `truncate -s BOYUT DOSYA`: dosyayı BOYUT bayta (K/M ekleri olabilir) kısaltır ya da (sıfır baytla) uzatır.
fn main(args: &[&str]) -> i32 {
    let (Some(&"-s"), Some(size), Some(path)) = (args.get(1), args.get(2).and_then(|text| parse_size(text)), args.get(3)) else {
        println!("kullanim: truncate -s BOYUT DOSYA");
        return 2;
    };
    let fd = open(path, O_WRONLY | O_CREAT);
    if fd < 0 {
        println!("truncate: {}: acilamadi ({})", path, fd);
        return 1;
    }
    let result = ftruncate(fd as u64, size);
    close(fd as u64);
    if result < 0 {
        println!("truncate: {}: hata ({})", path, result);
        return 1;
    }
    0
}

entry!(main);
