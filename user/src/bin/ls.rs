#![no_std]
#![no_main]

use userland::{O_RDONLY, Stat, close, entry, open, println, readdir, stat};

fn main(args: &[&str]) -> i32 {
    let directory = args.get(1).copied().unwrap_or(".");
    let fd = open(directory, O_RDONLY);
    if fd < 0 {
        println!("ls: {}: acilamadi ({})", directory, fd);
        return 1;
    }

    let mut index = 0;
    loop {
        let mut name = [0u8; 64];
        let length = readdir(fd as u64, index, &mut name);
        if length <= 0 {
            break;
        }
        let name = core::str::from_utf8(&name[..length as usize]).unwrap_or("?");

        // Dizin mi dosya mı görmek için "dizin/isim" yolunu bir yığın tamponunda kurup stat ediyoruz.
        let mut path = [0u8; 256];
        let base = directory.trim_end_matches('/');
        let mut used = 0;
        for part in [base, "/", name] {
            let bytes = part.as_bytes();
            if used + bytes.len() <= path.len() {
                path[used..used + bytes.len()].copy_from_slice(bytes);
                used += bytes.len();
            }
        }
        let mut info = Stat::default();
        let is_directory = core::str::from_utf8(&path[..used]).map(|full| stat(full, &mut info) == 0 && info.kind == 2).unwrap_or(false);
        if is_directory {
            println!("{}/", name);
        } else {
            println!("{}", name);
        }
        index += 1;
    }
    close(fd as u64);
    0
}

entry!(main);
