#![no_std]
#![no_main]

use core::cell::UnsafeCell;
use core::cmp::Ordering;
use userland::{O_RDONLY, StaticBuf, close, entry, open, println, read_to_end, write_all};

const CAPACITY: usize = 256 * 1024;
const MAX_LINES: usize = 8192;
static BUFFER: StaticBuf<CAPACITY> = StaticBuf::new();

/// Satır dizini: (başlangıç, uzunluk) çiftleri. Hizalama için ayrı, türlü bir statik.
struct Index(UnsafeCell<[(u32, u32); MAX_LINES]>);
unsafe impl Sync for Index {}
static INDEX: Index = Index(UnsafeCell::new([(0, 0); MAX_LINES]));

/// Satırın başındaki (boşluk atlanmış, işaretli) tam sayı; sayı yoksa 0.
fn leading_number(line: &[u8]) -> i64 {
    let mut index = 0;
    while index < line.len() && line[index] == b' ' {
        index += 1;
    }
    let negative = index < line.len() && line[index] == b'-';
    if negative || (index < line.len() && line[index] == b'+') {
        index += 1;
    }
    let mut value: i64 = 0;
    while index < line.len() && line[index].is_ascii_digit() {
        value = value.saturating_mul(10).saturating_add((line[index] - b'0') as i64);
        index += 1;
    }
    if negative { -value } else { value }
}

/// `sort [-r] [-n] [-u] [DOSYA]`: satırları sıralar (bayt sırası; `-n` sayısal, `-r` ters, `-u` yinelenenleri atar).
/// En çok 256 KiB ve 8192 satır; fazlası atılır.
fn main(args: &[&str]) -> i32 {
    let (mut reverse, mut numeric, mut unique) = (false, false, false);
    let mut path = None;
    for arg in &args[1.min(args.len())..] {
        match *arg {
            "-r" => reverse = true,
            "-n" => numeric = true,
            "-u" => unique = true,
            "-rn" | "-nr" => {
                reverse = true;
                numeric = true;
            }
            other if other.starts_with('-') && other.len() > 1 => {
                println!("kullanim: sort [-r] [-n] [-u] [DOSYA]");
                return 2;
            }
            other => path = Some(other),
        }
    }
    let fd = match path {
        Some(path) => {
            let fd = open(path, O_RDONLY);
            if fd < 0 {
                println!("sort: {}: acilamadi ({})", path, fd);
                return 1;
            }
            fd as u64
        }
        None => 0,
    };
    let buffer = BUFFER.get();
    let (length, complete) = match read_to_end(fd, buffer) {
        Ok(result) => result,
        Err(error) => {
            println!("sort: okuma hatasi ({})", error);
            return 1;
        }
    };
    if fd != 0 {
        close(fd);
    }
    if !complete {
        println!("sort: uyari: girdi 256 KiB'tan buyuk, fazlasi atildi");
    }
    let data = &buffer[..length];

    let index: &mut [(u32, u32); MAX_LINES] = unsafe { &mut *INDEX.0.get() };
    let mut count = 0;
    let mut start = 0;
    for (position, &byte) in data.iter().enumerate() {
        if byte == b'\n' {
            if count == MAX_LINES {
                println!("sort: uyari: 8192 satirdan fazlasi atildi");
                break;
            }
            index[count] = (start as u32, (position - start) as u32);
            count += 1;
            start = position + 1;
        }
    }
    if start < data.len() && count < MAX_LINES {
        index[count] = (start as u32, (data.len() - start) as u32); // sondaki satır sonsuz
        count += 1;
    }
    let slice = &mut index[..count];
    let line = |entry: &(u32, u32)| &data[entry.0 as usize..(entry.0 + entry.1) as usize];
    slice.sort_unstable_by(|a, b| {
        let (left, right) = (line(a), line(b));
        let order = if numeric {
            leading_number(left).cmp(&leading_number(right)).then_with(|| left.cmp(right))
        } else {
            left.cmp(right)
        };
        if reverse { order.reverse() } else { order }
    });
    let mut previous: Option<&[u8]> = None;
    for entry in slice.iter() {
        let current = line(entry);
        if unique && previous.is_some_and(|last| last.cmp(current) == Ordering::Equal) {
            continue;
        }
        previous = Some(current);
        if write_all(1, current) < 0 || write_all(1, b"\n") < 0 {
            return 1;
        }
    }
    0
}

entry!(main);
