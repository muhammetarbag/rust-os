#![no_std]
#![no_main]

use userland::{O_CREAT, O_WRONLY, close, entry, open, println, touch};

/// `touch DOSYA...`: dosya yoksa oluşturur, varsa değişiklik zamanını şimdiye ayarlar.
fn main(args: &[&str]) -> i32 {
    if args.len() < 2 {
        println!("kullanim: touch DOSYA...");
        return 2;
    }
    let mut status = 0;
    for path in &args[1..] {
        let fd = open(path, O_WRONLY | O_CREAT);
        if fd < 0 {
            // dizin gibi yazma için açılamayanların yalnızca zamanı güncellenir
            if touch(path) < 0 {
                println!("touch: {}: hata ({})", path, fd);
                status = 1;
            }
            continue;
        }
        close(fd as u64);
        let result = touch(path);
        if result < 0 {
            println!("touch: {}: zaman ayarlanamadi ({})", path, result);
            status = 1;
        }
    }
    status
}

entry!(main);
