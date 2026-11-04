#![no_std]
#![no_main]

use userland::{O_CREAT, O_TRUNC, O_WRONLY, close, connect_tcp, entry, open, println, read, resolve, socket_tcp, write, write_all};

const MAX_HEADER: usize = 8192;

/// `wget http://HOST[:PORT]/yol [DOSYA]`: HTTP/1.0 GET. Gövde DOSYA'ya (yoksa stdout'a) yazılır; özet satırı
/// stderr yerine tanımlayıcı 2'ye gider. HOST bir IPv4 adresi ya da DNS adı olabilir.
fn main(args: &[&str]) -> i32 {
    let Some(url) = args.get(1).and_then(|text| text.strip_prefix("http://")) else {
        println!("kullanim: wget http://HOST[:PORT]/yol [DOSYA]");
        return 2;
    };
    let (host_port, path) = match url.find('/') {
        Some(index) => (&url[..index], &url[index..]),
        None => (url, "/"),
    };
    let (host, port) = match host_port.split_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().ok()),
        None => (host_port, Some(80)),
    };
    let Some(port) = port else {
        println!("wget: gecersiz port: {}", host_port);
        return 2;
    };
    let ip = match resolve(host) {
        Ok(ip) => ip,
        Err(error) => {
            println!("wget: {} cozumlenemedi ({})", host, error);
            return 1;
        }
    };

    let socket = socket_tcp();
    if socket < 0 {
        println!("wget: soket acilamadi ({})", socket);
        return 1;
    }
    let socket = socket as u64;
    let result = connect_tcp(socket, ip, port);
    if result < 0 {
        println!("wget: baglanti kurulamadi ({})", result);
        return 1;
    }
    let mut request = [0u8; 512];
    let length = {
        use core::fmt::Write;
        struct Cursor<'a>(&'a mut [u8], usize);
        impl Write for Cursor<'_> {
            fn write_str(&mut self, text: &str) -> core::fmt::Result {
                let end = self.1 + text.len();
                if end > self.0.len() {
                    return Err(core::fmt::Error);
                }
                self.0[self.1..end].copy_from_slice(text.as_bytes());
                self.1 = end;
                Ok(())
            }
        }
        let mut cursor = Cursor(&mut request, 0);
        if write!(cursor, "GET {} HTTP/1.0\r\nHost: {}\r\nConnection: close\r\n\r\n", path, host_port).is_err() {
            println!("wget: yol cok uzun");
            return 2;
        }
        cursor.1
    };
    let result = write_all(socket, &request[..length]);
    if result < 0 {
        println!("wget: istek gonderilemedi ({})", result);
        return 1;
    }

    // Başlıkları oku
    let mut header = [0u8; MAX_HEADER];
    let mut filled = 0;
    let body_start = loop {
        if filled == header.len() {
            println!("wget: baslik cok uzun");
            return 1;
        }
        let count = read(socket, &mut header[filled..]);
        if count < 0 {
            println!("wget: okuma hatasi ({})", count);
            return 1;
        }
        if count == 0 {
            println!("wget: baslik bitmeden baglanti kapandi");
            return 1;
        }
        let from = filled.saturating_sub(3);
        filled += count as usize;
        if let Some(index) = header[from..filled].windows(4).position(|window| window == b"\r\n\r\n") {
            break from + index + 4;
        }
    };
    let head = core::str::from_utf8(&header[..body_start]).unwrap_or("");
    let status_line = head.lines().next().unwrap_or("");
    if status_line.split(' ').nth(1) != Some("200") {
        println!("wget: sunucu yaniti: {}", status_line);
        return 1;
    }
    let expected = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("content-length") { value.trim().parse::<u64>().ok() } else { None }
    });

    let output = match args.get(2) {
        Some(file) => {
            let fd = open(file, O_WRONLY | O_CREAT | O_TRUNC);
            if fd < 0 {
                println!("wget: {}: acilamadi ({})", file, fd);
                return 1;
            }
            fd as u64
        }
        None => 1,
    };
    let mut received = (filled - body_start) as u64;
    if received > 0 && write_all(output, &header[body_start..filled]) < 0 {
        println!("wget: yazma hatasi");
        return 1;
    }
    let mut buffer = [0u8; 4096];
    loop {
        let count = read(socket, &mut buffer);
        if count < 0 {
            println!("wget: okuma hatasi ({})", count);
            return 1;
        }
        if count == 0 {
            break;
        }
        if write_all(output, &buffer[..count as usize]) < 0 {
            println!("wget: yazma hatasi");
            return 1;
        }
        received += count as u64;
    }
    close(socket);
    if output != 1 {
        close(output);
    }
    if expected.is_some_and(|length| length != received) {
        println!("wget: eksik veri: {} bayt bekleniyordu, {} alindi", expected.unwrap_or(0), received);
        return 1;
    }
    let mut summary = [0u8; 64];
    let text = {
        use core::fmt::Write;
        struct Cursor<'a>(&'a mut [u8], usize);
        impl Write for Cursor<'_> {
            fn write_str(&mut self, text: &str) -> core::fmt::Result {
                let end = self.1 + text.len();
                if end > self.0.len() {
                    return Err(core::fmt::Error);
                }
                self.0[self.1..end].copy_from_slice(text.as_bytes());
                self.1 = end;
                Ok(())
            }
        }
        let mut cursor = Cursor(&mut summary, 0);
        let _ = writeln!(cursor, "wget: {} bayt indirildi", received);
        cursor.1
    };
    write(2, &summary[..text]);
    0
}

entry!(main);
