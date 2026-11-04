#![no_std]
#![no_main]

//! `ed DOSYA`: klasik satır düzenleyici (POSIX ed'in küçük bir alt kümesi). Komutlar stdin'den satır satır okunur
//! (terminalden ya da `ed dosya < betik`). Komut isteminde istem işareti yoktur.
//!
//! Adresler: `N`, `.` (geçerli satır), `$` (son satır), `N,M`, `,` (tümü). Komutlar:
//!   p  yaz            n  numaralı yaz      =  satır numarası     N  (yalnızca adres) o satıra git ve yaz
//!   a  sonrasına ekle i  öncesine ekle     c  değiştir           d  sil
//!   s/eski/yeni/  ilk eşleşmeyi değiştir   w [dosya]  kaydet     q  çık (kaydedilmemişse ikinci q)   Q  zorla çık
//!   h  yardım
//! Ekleme kipi (a/i/c) tek başına `.` olan satırla biter.

use userland::{O_CREAT, O_RDONLY, O_TRUNC, O_WRONLY, StaticBuf, close, entry, open, print, println, read, read_to_end, write_all};

const CAPACITY: usize = 128 * 1024;
const MAX_LINE: usize = 1024;
static TEXT: StaticBuf<CAPACITY> = StaticBuf::new();

/// Terminal de dosya da olabilen stdin'den satır okuyucu: bir `read` birden çok satır getirebilir.
struct Reader {
    buffer: [u8; 2048],
    start: usize,
    end: usize,
    eof: bool,
}

impl Reader {
    fn new() -> Self {
        Self { buffer: [0; 2048], start: 0, end: 0, eof: false }
    }

    /// Bir satırı (satır sonu dahil) `line`'a okur; uzunluğunu döndürür. Girdi bittiyse `None`.
    fn next_line(&mut self, line: &mut [u8; MAX_LINE]) -> Option<usize> {
        let mut length = 0;
        loop {
            while self.start < self.end {
                let byte = self.buffer[self.start];
                self.start += 1;
                if length < MAX_LINE {
                    line[length] = byte;
                    length += 1;
                }
                if byte == b'\n' {
                    return Some(length);
                }
            }
            if self.eof {
                return if length > 0 { Some(length) } else { None };
            }
            let count = read(0, &mut self.buffer);
            if count <= 0 {
                self.eof = true;
                continue;
            }
            self.start = 0;
            self.end = count as usize;
        }
    }
}

struct Editor {
    len: usize,
    /// Geçerli satır (1 tabanlı; metin boşken 0).
    current: usize,
    modified: bool,
    warned: bool,
}

impl Editor {
    fn text(&self) -> &'static mut [u8; CAPACITY] {
        TEXT.get()
    }

    fn line_count(&self) -> usize {
        self.text()[..self.len].iter().filter(|&&byte| byte == b'\n').count()
    }

    /// `line` numaralı satırın başlangıç ofseti; `line == satır sayısı + 1` ise metnin sonu.
    fn offset_of(&self, line: usize) -> usize {
        let text = self.text();
        let mut seen = 1;
        if line <= 1 {
            return 0;
        }
        for index in 0..self.len {
            if text[index] == b'\n' {
                seen += 1;
                if seen == line {
                    return index + 1;
                }
            }
        }
        self.len
    }

    /// `start..end` aralığını `new` ile değiştirir. Sığmazsa `false`.
    fn splice(&mut self, start: usize, end: usize, new: &[u8]) -> bool {
        let new_len = self.len - (end - start) + new.len();
        if new_len > CAPACITY {
            return false;
        }
        let text = self.text();
        text.copy_within(end..self.len, start + new.len());
        text[start..start + new.len()].copy_from_slice(new);
        self.len = new_len;
        self.modified = true;
        true
    }

    fn print_line(&self, number: usize, numbered: bool) {
        let start = self.offset_of(number);
        let end = self.offset_of(number + 1);
        if numbered {
            print!("{}\t", number);
        }
        write_all(1, &self.text()[start..end]);
    }
}

fn error(message: &str) {
    println!("? {}", message);
}

/// `text`'in başındaki bir adresi ayrıştırır: sayı, `.`, `$`. (adres, kullanılan bayt)
fn parse_address(text: &[u8], current: usize, last: usize) -> Option<(usize, usize)> {
    match text.first()? {
        b'.' => Some((current, 1)),
        b'$' => Some((last, 1)),
        b'0'..=b'9' => {
            let mut value = 0usize;
            let mut used = 0;
            while used < text.len() && text[used].is_ascii_digit() {
                value = value.saturating_mul(10).saturating_add((text[used] - b'0') as usize);
                used += 1;
            }
            Some((value, used))
        }
        _ => None,
    }
}

fn write_file(editor: &Editor, path: &str) -> bool {
    let fd = open(path, O_WRONLY | O_CREAT | O_TRUNC);
    if fd < 0 {
        error("dosya yazilamadi");
        return false;
    }
    let ok = write_all(fd as u64, &editor.text()[..editor.len]) >= 0;
    close(fd as u64);
    if ok {
        println!("{}", editor.len);
    } else {
        error("yazma hatasi");
    }
    ok
}

/// Ekleme kipi: `.` satırına kadar satırları `at` ofsetinden başlayarak ekler. Eklenen son satırın numarasını döndürür.
fn input_mode(editor: &mut Editor, reader: &mut Reader, mut offset: usize, mut line_number: usize) -> usize {
    let mut line = [0u8; MAX_LINE];
    while let Some(mut length) = reader.next_line(&mut line) {
        if length >= 2 && line[length - 1] == b'\n' && line[length - 2] == b'\r' {
            line[length - 2] = b'\n';
            length -= 1;
        }
        if &line[..length] == b".\n" || &line[..length] == b"." {
            break;
        }
        let mut with_newline = [0u8; MAX_LINE + 1];
        with_newline[..length].copy_from_slice(&line[..length]);
        let mut total = length;
        if line[length - 1] != b'\n' {
            with_newline[total] = b'\n';
            total += 1;
        }
        if !editor.splice(offset, offset, &with_newline[..total]) {
            error("bellek dolu");
            break;
        }
        offset += total;
        line_number += 1;
    }
    line_number
}

fn main(args: &[&str]) -> i32 {
    let Some(path) = args.get(1).copied() else {
        println!("kullanim: ed DOSYA");
        return 2;
    };
    let mut editor = Editor { len: 0, current: 0, modified: false, warned: false };
    let fd = open(path, O_RDONLY);
    if fd >= 0 {
        match read_to_end(fd as u64, editor.text()) {
            Ok((length, complete)) => {
                editor.len = length;
                if !complete {
                    println!("ed: uyari: dosya 128 KiB'tan buyuk, fazlasi atildi");
                }
            }
            Err(_) => {
                println!("ed: {}: okunamadi", path);
                return 1;
            }
        }
        close(fd as u64);
        if editor.len > 0 && editor.text()[editor.len - 1] != b'\n' && editor.len < CAPACITY {
            editor.text()[editor.len] = b'\n';
            editor.len += 1;
        }
        editor.current = editor.line_count();
        println!("{}", editor.len);
    } else {
        println!("{}: yeni dosya", path);
    }

    let mut reader = Reader::new();
    let mut line = [0u8; MAX_LINE];
    loop {
        let Some(length) = reader.next_line(&mut line) else {
            return 0; // girdi bitti
        };
        let mut command = &line[..length];
        while command.last().is_some_and(|&byte| byte == b'\n' || byte == b'\r') {
            command = &command[..command.len() - 1];
        }
        let last = editor.line_count();

        // Adres(ler)
        let (mut first_address, mut second_address) = (None, None);
        let mut position = 0;
        if command.first() == Some(&b',') && command.get(1).is_none_or(|byte| !byte.is_ascii_digit()) {
            (first_address, second_address) = (Some(1), Some(last));
            position = 1;
        } else if command.first() == Some(&b'%') {
            (first_address, second_address) = (Some(1), Some(last));
            position = 1;
        } else if let Some((value, used)) = parse_address(command, editor.current, last) {
            second_address = Some(value);
            position = used;
            if command.get(position) == Some(&b',') {
                if let Some((second, more)) = parse_address(&command[position + 1..], editor.current, last) {
                    first_address = Some(value);
                    second_address = Some(second);
                    position += 1 + more;
                }
            }
        }
        let rest = &command[position..];
        let name = rest.first().copied();
        let argument = core::str::from_utf8(rest.get(1..).unwrap_or(&[])).unwrap_or("").trim();

        let (default_first, default_second) = (editor.current, editor.current);
        let first = first_address.or(second_address).unwrap_or(default_first);
        let second = second_address.unwrap_or(default_second);
        let in_range = |line: usize| line >= 1 && line <= last;

        if name != Some(b'q') {
            editor.warned = false;
        }
        match name {
            None => {
                if second_address.is_some() {
                    if !in_range(second) {
                        error("gecersiz adres");
                        continue;
                    }
                    editor.current = second;
                    editor.print_line(second, false);
                }
            }
            Some(b'p') | Some(b'n') => {
                if !in_range(first) || !in_range(second) || first > second {
                    error("gecersiz adres");
                    continue;
                }
                for number in first..=second {
                    editor.print_line(number, name == Some(b'n'));
                }
                editor.current = second;
            }
            Some(b'=') => println!("{}", if second_address.is_some() { second } else { last }),
            Some(b'a') | Some(b'i') | Some(b'c') => {
                let (insert_at, mut current) = match name {
                    Some(b'a') => {
                        if second > last {
                            error("gecersiz adres");
                            continue;
                        }
                        (editor.offset_of(second + 1), second)
                    }
                    Some(b'i') => {
                        if second > last + 1 || (second == 0 && last > 0) {
                            error("gecersiz adres");
                            continue;
                        }
                        let line = second.max(1);
                        (editor.offset_of(line), line - 1)
                    }
                    _ => {
                        if !in_range(first) || !in_range(second) || first > second {
                            error("gecersiz adres");
                            continue;
                        }
                        let (start, end) = (editor.offset_of(first), editor.offset_of(second + 1));
                        editor.splice(start, end, b"");
                        (start, first - 1)
                    }
                };
                current = input_mode(&mut editor, &mut reader, insert_at, current);
                editor.current = current;
            }
            Some(b'd') => {
                if !in_range(first) || !in_range(second) || first > second {
                    error("gecersiz adres");
                    continue;
                }
                let (start, end) = (editor.offset_of(first), editor.offset_of(second + 1));
                editor.splice(start, end, b"");
                let remaining = editor.line_count();
                editor.current = first.min(remaining);
            }
            Some(b's') => {
                // s/eski/yeni/
                let bytes = rest.get(1..).unwrap_or(&[]);
                let (Some(&delimiter), true) = (bytes.first(), bytes.len() >= 2) else {
                    error("kullanim: s/eski/yeni/");
                    continue;
                };
                let mut parts = bytes[1..].splitn(3, |&byte| byte == delimiter);
                let (Some(old), Some(new)) = (parts.next(), parts.next()) else {
                    error("kullanim: s/eski/yeni/");
                    continue;
                };
                if old.is_empty() || !in_range(first) || !in_range(second) || first > second {
                    error("gecersiz adres ya da bos desen");
                    continue;
                }
                let mut replaced = false;
                for number in first..=second {
                    let start = editor.offset_of(number);
                    let end = editor.offset_of(number + 1);
                    let found = editor.text()[start..end].windows(old.len()).position(|window| window == old);
                    if let Some(at) = found {
                        if !editor.splice(start + at, start + at + old.len(), new) {
                            error("bellek dolu");
                            break;
                        }
                        replaced = true;
                        editor.current = number;
                    }
                }
                if !replaced {
                    error("eslesme yok");
                }
            }
            Some(b'w') => {
                let target = if argument.is_empty() { path } else { argument };
                if write_file(&editor, target) && target == path {
                    editor.modified = false;
                }
            }
            Some(b'q') => {
                if editor.modified && !editor.warned {
                    error("kaydedilmemis degisiklik var (cikmak icin tekrar q, kaydetmek icin w)");
                    editor.warned = true;
                    continue;
                }
                return 0;
            }
            Some(b'Q') => return 0,
            Some(b'h') => {
                println!("adresler: N . $ N,M ,   komutlar: p n = a i c d s/eski/yeni/ w [dosya] q Q h");
                println!("ekleme kipi (a/i/c) tek basina '.' satiriyla biter");
            }
            Some(_) => error("bilinmeyen komut (h: yardim)"),
        }
    }
}

entry!(main);
