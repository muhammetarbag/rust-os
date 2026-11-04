#![no_std]
#![no_main]

use userland::{O_RDONLY, StaticBuf, close, entry, open, print, println, read, read_to_end, write_all};

const CAPACITY: usize = 256 * 1024;
const PAGE_LINES: usize = 20;
static BUFFER: StaticBuf<CAPACITY> = StaticBuf::new();

/// `more [DOSYA]`: sayfa sayfa gösterir (20 satır). Her sayfadan sonra Enter devam, `q` + Enter çıkar. Klavye girişi
/// stdin'den okunduğundan sayfalama yalnızca DOSYA verildiğinde çalışır; stdin boru ise hepsi basılır.
fn main(args: &[&str]) -> i32 {
    let Some(path) = args.get(1) else {
        let buffer = BUFFER.get();
        return match read_to_end(0, buffer) {
            Ok((length, _)) => {
                write_all(1, &buffer[..length]);
                0
            }
            Err(_) => 1,
        };
    };
    let fd = open(path, O_RDONLY);
    if fd < 0 {
        println!("more: {}: acilamadi ({})", path, fd);
        return 1;
    }
    let buffer = BUFFER.get();
    let Ok((length, _)) = read_to_end(fd as u64, buffer) else {
        println!("more: okuma hatasi");
        return 1;
    };
    close(fd as u64);
    let data = &buffer[..length];
    let mut start = 0;
    while start < data.len() {
        let mut end = start;
        let mut lines = 0;
        while end < data.len() && lines < PAGE_LINES {
            if data[end] == b'\n' {
                lines += 1;
            }
            end += 1;
        }
        write_all(1, &data[start..end]);
        start = end;
        if start >= data.len() {
            break;
        }
        print!("--More-- (Enter: devam, q: cik) ");
        let mut answer = [0u8; 16];
        let count = read(0, &mut answer);
        if count <= 0 || answer[0] == b'q' {
            println!();
            break;
        }
    }
    0
}

entry!(main);
