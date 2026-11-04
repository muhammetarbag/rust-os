#![no_std]
#![no_main]

use userland::{EBADF, EFAULT, SYS_WRITE, entry, println, syscall};

fn main(_args: &[&str]) -> i32 {
    // Eşlenmemiş kullanıcı adresi
    let unmapped = syscall(SYS_WRITE, 1, 0xdead_0000, 16);
    // Kernel adres alanını gösteren işaretçi
    let kernel = syscall(SYS_WRITE, 1, 0xffff_8000_0000_0000, 16);
    // Taşan uzunluk
    let overflow = syscall(SYS_WRITE, 1, u64::MAX - 4, 16);
    // Geçersiz dosya tanımlayıcı
    let bad_fd = syscall(SYS_WRITE, 99, 0x400000, 1);
    println!("badptr: {} {} {} {}", unmapped, kernel, overflow, bad_fd);

    if unmapped == EFAULT && kernel == EFAULT && overflow == EFAULT && bad_fd == EBADF { 0 } else { 1 }
}

entry!(main);
