#![no_std]
#![no_main]

use userland::{
    EEXIST, EISDIR, ENOENT, ENOTEMPTY, EROFS, O_APPEND, O_CREAT, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY, SEEK_END, SEEK_SET, Stat, close, dup2, entry, exit, fork, fstat, lseek, mkdir, open, println,
    read, readdir, unlink, waitpid, write,
};

/// Koşul sağlanmazsa hangi adımda düştüğünü yazıp o numarayla çıkar.
macro_rules! ensure {
    ($step:expr, $cond:expr) => {
        if !$cond {
            println!("fstest: adim {} basarisiz: {}", $step, stringify!($cond));
            exit($step);
        }
    };
}

const MAX_NAMES: usize = 32;

fn list(path: &str, names: &mut [[u8; 32]; MAX_NAMES]) -> usize {
    let fd = open(path, O_RDONLY);
    ensure!(40, fd >= 0);
    let mut count = 0;
    let mut buffer = [0u8; 32];
    loop {
        let length = readdir(fd as u64, count as u64, &mut buffer);
        ensure!(41, length >= 0);
        if length == 0 {
            break;
        }
        ensure!(42, count < names.len());
        names[count] = [0; 32];
        names[count][..length as usize].copy_from_slice(&buffer[..length as usize]);
        count += 1;
    }
    close(fd as u64);
    count
}

fn has(names: &[[u8; 32]; MAX_NAMES], count: usize, wanted: &str) -> bool {
    names[..count].iter().any(|name| name.starts_with(wanted.as_bytes()) && name[wanted.len()] == 0)
}

fn main(_args: &[&str]) -> i32 {
    // 1) /bin (tar, salt okunur) içindeki bir programı oku
    let fd = open("/bin/hello", O_RDONLY);
    ensure!(1, fd >= 3);
    let mut magic = [0u8; 4];
    ensure!(2, read(fd as u64, &mut magic) == 4);
    ensure!(3, magic == *b"\x7fELF");
    let mut stat = Stat::default();
    ensure!(4, fstat(fd as u64, &mut stat) == 0);
    ensure!(5, stat.size > 100 && stat.is_file());
    close(fd as u64);

    // 2) /tmp'de oluştur, yaz, geri oku, ofset
    let fd = open("/tmp/a.txt", O_CREAT | O_RDWR | O_TRUNC) as u64;
    ensure!(10, (fd as i64) >= 3);
    ensure!(11, write(fd, b"merhaba dosya sistemi") == 21);
    ensure!(12, lseek(fd, 0, SEEK_SET) == 0);
    let mut text = [0u8; 21];
    ensure!(13, read(fd, &mut text) == 21);
    ensure!(14, &text == b"merhaba dosya sistemi");
    ensure!(15, lseek(fd, -5, SEEK_END) == 16);
    let mut tail = [0u8; 5];
    ensure!(16, read(fd, &mut tail) == 5);
    ensure!(17, &tail == b"stemi");
    ensure!(18, read(fd, &mut tail) == 0);
    close(fd);

    // 3) ekleme kipi
    let fd = open("/tmp/a.txt", O_WRONLY | O_APPEND) as u64;
    ensure!(20, write(fd, b"!") == 1);
    close(fd);
    ensure!(21, userland::stat("/tmp/a.txt", &mut stat) == 0 && stat.size == 22);

    // 4) dizinler
    ensure!(30, mkdir("/tmp/d") == 0);
    ensure!(31, mkdir("/tmp/d") == EEXIST);
    let fd = open("/tmp/d/x", O_CREAT | O_WRONLY);
    ensure!(32, fd >= 0);
    close(fd as u64);
    let mut names = [[0u8; 32]; MAX_NAMES];
    let count = list("/tmp", &mut names);
    ensure!(33, count == 2 && has(&names, count, "a.txt") && has(&names, count, "d"));
    let count = list("/bin", &mut names);
    ensure!(34, count >= 5 && has(&names, count, "hello") && has(&names, count, "fstest"));

    // 5) silme
    ensure!(50, unlink("/tmp/d") == ENOTEMPTY);
    ensure!(51, unlink("/tmp/d/x") == 0);
    ensure!(52, unlink("/tmp/d") == 0);
    ensure!(53, open("/tmp/d/x", O_RDONLY) == ENOENT);
    ensure!(54, unlink("/tmp/yok") == ENOENT);

    // 6) salt okunur ve dizin kuralları
    let fd = open("/bin/hello", O_WRONLY);
    ensure!(60, fd >= 0);
    ensure!(61, write(fd as u64, b"x") == EROFS);
    close(fd as u64);
    ensure!(62, open("/bin/yeni", O_CREAT | O_WRONLY) == EROFS);
    ensure!(63, open("/tmp", O_WRONLY) == EISDIR);
    ensure!(64, open("/tmp/a.txt/altinda", O_RDONLY) < 0);

    // 7) dup2 ile yönlendirme: çocuk stdout'u dosyaya çevirir, ebeveyn dosyadan okur
    let out = open("/tmp/out.txt", O_CREAT | O_WRONLY | O_TRUNC);
    ensure!(70, out >= 0);
    let child = fork();
    ensure!(71, child >= 0);
    if child == 0 {
        ensure!(72, dup2(out as u64, 1) == 1);
        println!("yonlendirildi");
        exit(0);
    }
    ensure!(73, waitpid(child as u64) == 0);
    close(out as u64);
    let fd = open("/tmp/out.txt", O_RDONLY) as u64;
    let mut captured = [0u8; 32];
    let length = read(fd, &mut captured);
    ensure!(74, length == 14 && &captured[..14] == b"yonlendirildi\n");
    close(fd);

    // 8) geçersiz tanımlayıcı
    ensure!(80, read(77, &mut captured) < 0);
    ensure!(81, close(77) < 0);

    println!("fstest: tum adimlar basarili");
    0
}

entry!(main);
