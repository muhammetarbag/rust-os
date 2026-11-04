#![no_std]
#![no_main]

use userland::{O_RDONLY, StaticBuf, close, entry, open, println, read, write_all};

const CAPACITY: usize = 256 * 1024;
static BUFFER: StaticBuf<CAPACITY> = StaticBuf::new();

/// Girdiyi okur (çok büyükse yalnızca son kısmı tutar) ve son `lines` satırı yazar.
fn print_tail(fd: u64, lines: usize) -> bool {
    let buffer = BUFFER.get();
    let mut filled = 0;
    loop {
        if filled == buffer.len() {
            // Doluysa ilk yarıyı at: sondaki satırlar zaten ikinci yarıda
            let half = buffer.len() / 2;
            buffer.copy_within(half.., 0);
            filled -= half;
        }
        let count = read(fd, &mut buffer[filled..]);
        if count < 0 {
            return false;
        }
        if count == 0 {
            break;
        }
        filled += count as usize;
    }
    let data = &buffer[..filled];
    // Sondaki satır sonunu saymayıp geriye doğru `lines` satır sonu ara
    let mut start = 0;
    let mut seen = 0;
    let trimmed = if data.last() == Some(&b'\n') { data.len() - 1 } else { data.len() };
    for index in (0..trimmed).rev() {
        if data[index] == b'\n' {
            seen += 1;
            if seen == lines {
                start = index + 1;
                break;
            }
        }
    }
    if lines == 0 {
        return true;
    }
    write_all(1, &data[start..]) >= 0
}

/// `tail [-n N] [DOSYA]`: son N satır (varsayılan 10). Dosya yoksa stdin. En çok 256 KiB okunur (sondaki kısım tutulur).
fn main(args: &[&str]) -> i32 {
    let mut lines = 10;
    let mut files = &args[1.min(args.len())..];
    if let Some(&first) = files.first() {
        if first == "-n" {
            let Some(number) = files.get(1).and_then(|text| text.parse::<usize>().ok()) else {
                println!("kullanim: tail [-n N] [DOSYA]");
                return 2;
            };
            lines = number;
            files = &files[2..];
        } else if let Some(number) = first.strip_prefix('-').and_then(|text| text.parse::<usize>().ok()) {
            lines = number;
            files = &files[1..];
        }
    }
    let Some(path) = files.first() else {
        return if print_tail(0, lines) { 0 } else { 1 };
    };
    let fd = open(path, O_RDONLY);
    if fd < 0 {
        println!("tail: {}: acilamadi ({})", path, fd);
        return 1;
    }
    let ok = print_tail(fd as u64, lines);
    close(fd as u64);
    if ok { 0 } else { 1 }
}

entry!(main);
