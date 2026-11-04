#![no_std]
#![no_main]

use userland::{O_RDONLY, StaticBuf, close, entry, open, print, println, read_to_end, write_all};

const CAPACITY: usize = 256 * 1024;
static BUFFER: StaticBuf<CAPACITY> = StaticBuf::new();

fn emit(count: usize, line: &[u8], with_count: bool) {
    if with_count {
        print!("{:>7} ", count);
    }
    write_all(1, line);
    write_all(1, b"\n");
}

/// `uniq [-c] [DOSYA]`: art arda gelen aynı satırları tek yazar (`-c`: önüne tekrar sayısını koyar).
fn main(args: &[&str]) -> i32 {
    let mut with_count = false;
    let mut path = None;
    for arg in &args[1.min(args.len())..] {
        match *arg {
            "-c" => with_count = true,
            other if other.starts_with('-') && other.len() > 1 => {
                println!("kullanim: uniq [-c] [DOSYA]");
                return 2;
            }
            other => path = Some(other),
        }
    }
    let fd = match path {
        Some(path) => {
            let fd = open(path, O_RDONLY);
            if fd < 0 {
                println!("uniq: {}: acilamadi ({})", path, fd);
                return 1;
            }
            fd as u64
        }
        None => 0,
    };
    let buffer = BUFFER.get();
    let (length, _) = match read_to_end(fd, buffer) {
        Ok(result) => result,
        Err(error) => {
            println!("uniq: okuma hatasi ({})", error);
            return 1;
        }
    };
    if fd != 0 {
        close(fd);
    }
    let data = &buffer[..length];
    let mut previous: Option<&[u8]> = None;
    let mut count = 0;
    let mut start = 0;
    while start < data.len() {
        let end = data[start..].iter().position(|&byte| byte == b'\n').map_or(data.len(), |offset| start + offset);
        let line = &data[start..end];
        start = end + 1;
        match previous {
            Some(last) if last == line => count += 1,
            Some(last) => {
                emit(count, last, with_count);
                previous = Some(line);
                count = 1;
            }
            None => {
                previous = Some(line);
                count = 1;
            }
        }
    }
    if let Some(last) = previous {
        emit(count, last, with_count);
    }
    0
}

entry!(main);
