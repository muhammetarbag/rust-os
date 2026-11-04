#![no_std]
#![no_main]

use userland::{O_APPEND, O_CREAT, O_TRUNC, O_WRONLY, close, entry, open, println, read, write_all};

const MAX_FILES: usize = 8;

/// `tee [-a] DOSYA...`: stdin'i hem stdout'a hem dosyalara yazar (`-a`: ekle).
fn main(args: &[&str]) -> i32 {
    let mut append = false;
    let mut paths = &args[1.min(args.len())..];
    if paths.first() == Some(&"-a") {
        append = true;
        paths = &paths[1..];
    }
    if paths.len() > MAX_FILES {
        println!("tee: en cok {} dosya", MAX_FILES);
        return 2;
    }
    let mut descriptors = [0u64; MAX_FILES];
    let mut opened = 0;
    let mut status = 0;
    for path in paths {
        let flags = O_WRONLY | O_CREAT | if append { O_APPEND } else { O_TRUNC };
        let fd = open(path, flags);
        if fd < 0 {
            println!("tee: {}: acilamadi ({})", path, fd);
            status = 1;
            continue;
        }
        descriptors[opened] = fd as u64;
        opened += 1;
    }
    let mut buffer = [0u8; 512];
    loop {
        let count = read(0, &mut buffer);
        if count < 0 {
            status = 1;
            break;
        }
        if count == 0 {
            break;
        }
        let chunk = &buffer[..count as usize];
        write_all(1, chunk);
        for &fd in &descriptors[..opened] {
            if write_all(fd, chunk) < 0 {
                status = 1;
            }
        }
    }
    for &fd in &descriptors[..opened] {
        close(fd);
    }
    status
}

entry!(main);
