#![no_std]
#![no_main]

use userland::{O_RDONLY, Stat, civil_from_unix, close, entry, join_path, open, println, readdir, stat};

/// `ls [-l] [DİZİN]`: dizin içeriği. `-l`: tür/izin, boyut, değişiklik zamanı (UTC) ve ad.
fn main(args: &[&str]) -> i32 {
    let long = args.get(1) == Some(&"-l");
    let rest = if long { &args[2..] } else { &args[1.min(args.len())..] };
    let directory = rest.first().copied().unwrap_or(".");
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
        let full = join_path(directory, name, &mut path);
        let mut info = Stat::default();
        let found = stat(full, &mut info) == 0;
        let is_directory = found && info.is_dir();
        if long {
            let (year, month, day, hour, minute, _) = civil_from_unix(info.times[2].max(0) as u64);
            println!(
                "{}rwxr-xr-x {:>9} {:04}-{:02}-{:02} {:02}:{:02} {}",
                if is_directory { 'd' } else { '-' },
                info.size,
                year,
                month,
                day,
                hour,
                minute,
                name
            );
        } else if is_directory {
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
