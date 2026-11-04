#![no_std]
#![no_main]

use userland::{O_RDONLY, close, entry, open, println, read, sleep};

/// `sum [-y] [DOSYA]`: girdideki (stdin ya da dosya) bayt sayısını ve baytların toplamını yazar. TCP testleri
/// indirilen verinin bütünlüğünü bununla denetler. `-y` (yavaş): 256 baytlık okumaların arasında 10 ms uyur;
/// böylece karşı taraf alıcı penceresini doldurur (pencere yönetimi testi).
fn main(args: &[&str]) -> i32 {
    let slow = args.get(1) == Some(&"-y");
    let args = if slow { &args[1..] } else { args };
    let fd = match args.get(1) {
        Some(path) => {
            let fd = open(path, O_RDONLY);
            if fd < 0 {
                println!("sum: {}: acilamadi ({})", path, fd);
                return 1;
            }
            fd as u64
        }
        None => 0,
    };
    let mut buffer = [0u8; 4096];
    let chunk = if slow { 256 } else { buffer.len() };
    let mut length = 0u64;
    let mut total = 0u64;
    loop {
        let count = read(fd, &mut buffer[..chunk]);
        if count < 0 {
            println!("sum: okuma hatasi ({})", count);
            return 1;
        }
        if count == 0 {
            break;
        }
        if slow {
            sleep(1);
        }
        length += count as u64;
        total += buffer[..count as usize].iter().map(|&byte| byte as u64).sum::<u64>();
    }
    if fd != 0 {
        close(fd);
    }
    println!("bayt={} toplam={}", length, total);
    0
}

entry!(main);
