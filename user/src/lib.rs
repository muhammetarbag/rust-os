#![no_std]

use core::arch::asm;
use core::fmt::{self, Write};

pub const SYS_WRITE: u64 = 0;
pub const SYS_EXIT: u64 = 1;
pub const SYS_GETPID: u64 = 2;
pub const SYS_FORK: u64 = 3;
pub const SYS_EXEC: u64 = 4;
pub const SYS_WAIT: u64 = 5;
pub const SYS_SLEEP: u64 = 6;

pub const EBADF: i64 = -9;
pub const EFAULT: i64 = -14;

/// Sistem çağrısı: rax = numara; rdi, rsi, rdx = argümanlar; sonuç rax'te.
pub fn syscall(number: u64, a: u64, b: u64, c: u64) -> i64 {
    let result: i64;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number as i64 => result,
            in("rdi") a,
            in("rsi") b,
            in("rdx") c,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack),
        );
    }
    result
}

pub fn write(fd: u64, buffer: &[u8]) -> i64 {
    syscall(SYS_WRITE, fd, buffer.as_ptr() as u64, buffer.len() as u64)
}

pub fn exit(code: i32) -> ! {
    syscall(SYS_EXIT, code as u64, 0, 0);
    loop {}
}

pub fn getpid() -> u64 {
    syscall(SYS_GETPID, 0, 0, 0) as u64
}

/// Çocukta 0, ebeveynde çocuğun pid'ini döndürür.
pub fn fork() -> i64 {
    syscall(SYS_FORK, 0, 0, 0)
}

pub fn exec(path: &str) -> i64 {
    syscall(SYS_EXEC, path.as_ptr() as u64, path.len() as u64, 0)
}

/// `pid` 0 ise herhangi bir çocuğu bekler. Çıkış kodunu döndürür.
pub fn wait(pid: u64) -> i64 {
    syscall(SYS_WAIT, pid, 0, 0)
}

pub fn sleep(ticks: u64) {
    syscall(SYS_SLEEP, ticks, 0, 0);
}

struct Stdout;

impl Write for Stdout {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        write(1, s.as_bytes());
        Ok(())
    }
}

pub fn _print(args: fmt::Arguments) {
    Stdout.write_fmt(args).ok();
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => ($crate::_print(format_args!($($arg)*)));
}

#[macro_export]
macro_rules! println {
    () => ($crate::print!("\n"));
    ($($arg:tt)*) => ($crate::print!("{}\n", format_args!($($arg)*)));
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("PANIC (kullanici): {}", info);
    exit(101)
}
