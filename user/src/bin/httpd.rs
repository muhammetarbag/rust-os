#![no_std]
#![no_main]

use userland::{O_RDONLY, Stat, accept, bind_tcp, close, entry, exit, fstat, listen, open, println, read, socket_tcp, write_all};

/// `httpd PORT [KOK]`: dosya sunan basit HTTP/1.0 sunucusu (bağlantıları sırayla işler). KOK dizini varsayılan
/// olarak `/`. `GET /__cik` sunucuyu sonlandırır (testler için).
fn respond(client: u64, root: &str) -> bool {
    let mut request = [0u8; 2048];
    let mut filled = 0;
    // Başlık sonuna kadar oku: kapatırken okunmamış veri kalırsa bağlantı RST ile kesilirdi.
    loop {
        let count = read(client, &mut request[filled..]);
        if count <= 0 {
            return true;
        }
        filled += count as usize;
        if request[..filled].windows(4).any(|window| window == b"\r\n\r\n") || filled == request.len() {
            break;
        }
    }
    let text = core::str::from_utf8(&request[..filled]).unwrap_or("");
    let line = text.lines().next().unwrap_or("");
    let mut parts = line.split(' ');
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if method != "GET" || !target.starts_with('/') || target.contains("..") {
        write_all(client, b"HTTP/1.0 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
        println!("httpd: {} -> 400", line);
        return true;
    }
    if target == "/__cik" {
        write_all(client, b"HTTP/1.0 200 OK\r\nContent-Length: 6\r\n\r\ntamam\n");
        println!("httpd: kapaniyor");
        return false;
    }
    let mut path = [0u8; 200];
    if root.len() + target.len() >= path.len() {
        write_all(client, b"HTTP/1.0 414 URI Too Long\r\nContent-Length: 0\r\n\r\n");
        return true;
    }
    path[..root.len()].copy_from_slice(root.as_bytes());
    path[root.len()..root.len() + target.len()].copy_from_slice(target.as_bytes());
    let path = core::str::from_utf8(&path[..root.len() + target.len()]).unwrap_or("/");
    let file = open(path, O_RDONLY);
    let mut stat = Stat::default();
    if file < 0 || fstat(file as u64, &mut stat) < 0 || !stat.is_file() {
        if file >= 0 {
            close(file as u64);
        }
        write_all(client, b"HTTP/1.0 404 Not Found\r\nContent-Length: 10\r\n\r\nbulunamadi");
        println!("httpd: GET {} -> 404", target);
        return true;
    }
    let size = stat.size;
    let mut header = [0u8; 96];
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
        let mut cursor = Cursor(&mut header, 0);
        let _ = write!(cursor, "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n", size);
        cursor.1
    };
    let mut sent = 0u64;
    if write_all(client, &header[..length]) >= 0 {
        let mut buffer = [0u8; 4096];
        loop {
            let count = read(file as u64, &mut buffer);
            if count <= 0 || write_all(client, &buffer[..count as usize]) < 0 {
                break;
            }
            sent += count as u64;
        }
    }
    close(file as u64);
    println!("httpd: GET {} -> 200 ({}/{} bayt)", target, sent, size);
    true
}

fn main(args: &[&str]) -> i32 {
    let Some(port) = args.get(1).and_then(|text| text.parse::<u16>().ok()) else {
        println!("kullanim: httpd PORT [KOK_DIZIN]");
        return 2;
    };
    let root = args.get(2).copied().unwrap_or("").trim_end_matches('/');
    let server = socket_tcp();
    if server < 0 {
        println!("httpd: soket acilamadi ({})", server);
        return 1;
    }
    let server = server as u64;
    let result = bind_tcp(server, port);
    if result < 0 {
        println!("httpd: bind basarisiz ({})", result);
        return 1;
    }
    let result = listen(server, 8);
    if result < 0 {
        println!("httpd: listen basarisiz ({})", result);
        return 1;
    }
    println!("httpd: {} numarali portu dinliyorum", port);
    loop {
        let mut from = ([0u8; 4], 0u16);
        let client = accept(server, &mut from);
        if client < 0 {
            println!("httpd: accept hatasi {}", client);
            return 1;
        }
        let keep_going = respond(client as u64, root);
        close(client as u64);
        if !keep_going {
            exit(0);
        }
    }
}

entry!(main);
