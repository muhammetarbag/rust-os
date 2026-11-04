#![no_std]

use core::arch::asm;
use core::fmt::{self, Write};

// Numaralar Linux x86_64 ile aynıdır; 400 ve üstü bu OS'a özgüdür.
pub const SYS_READ: u64 = 0;
pub const SYS_WRITE: u64 = 1;
pub const SYS_OPEN: u64 = 2;
pub const SYS_CLOSE: u64 = 3;
pub const SYS_STAT: u64 = 4;
pub const SYS_FSTAT: u64 = 5;
pub const SYS_LSEEK: u64 = 8;
pub const SYS_DUP2: u64 = 33;
pub const SYS_GETPID: u64 = 39;
pub const SYS_FORK: u64 = 57;
pub const SYS_EXECVE: u64 = 59;
pub const SYS_EXIT: u64 = 60;
pub const SYS_WAIT4: u64 = 61;
pub const SYS_MKDIR: u64 = 83;
pub const SYS_UNLINK: u64 = 87;
pub const SYS_READDIR: u64 = 400;
pub const SYS_SLEEP: u64 = 401;

pub const ENOENT: i64 = -2;
pub const EBADF: i64 = -9;
pub const ECHILD: i64 = -10;
pub const EFAULT: i64 = -14;
pub const EEXIST: i64 = -17;
pub const EISDIR: i64 = -21;
pub const EROFS: i64 = -30;
pub const ENOTEMPTY: i64 = -39;

pub const O_RDONLY: u64 = 0;
pub const O_WRONLY: u64 = 1;
pub const O_RDWR: u64 = 2;
pub const O_CREAT: u64 = 0o100;
pub const O_TRUNC: u64 = 0o1000;
pub const O_APPEND: u64 = 0o2000;

pub const SEEK_SET: u64 = 0;
pub const SEEK_CUR: u64 = 1;
pub const SEEK_END: u64 = 2;

const MAX_PATH: usize = 256;

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Stat {
    pub size: u64,
    /// 1 = dosya, 2 = dizin
    pub kind: u64,
}

/// Sistem çağrısı: rax = numara; rdi, rsi, rdx, r10 = argümanlar; sonuç rax'te.
pub fn syscall4(number: u64, a: u64, b: u64, c: u64, d: u64) -> i64 {
    let result: i64;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") number as i64 => result,
            in("rdi") a,
            in("rsi") b,
            in("rdx") c,
            in("r10") d,
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack),
        );
    }
    result
}

pub fn syscall(number: u64, a: u64, b: u64, c: u64) -> i64 {
    syscall4(number, a, b, c, 0)
}

/// `path`'i NUL ile bitirip bir yığın tamponuna koyar ve işaretçiyle çağırır.
fn with_cstr<R>(path: &str, f: impl FnOnce(u64) -> R) -> Option<R> {
    if path.len() >= MAX_PATH {
        return None;
    }
    let mut buffer = [0u8; MAX_PATH];
    buffer[..path.len()].copy_from_slice(path.as_bytes());
    Some(f(buffer.as_ptr() as u64))
}

pub fn read(fd: u64, buffer: &mut [u8]) -> i64 {
    syscall(SYS_READ, fd, buffer.as_mut_ptr() as u64, buffer.len() as u64)
}

pub fn write(fd: u64, buffer: &[u8]) -> i64 {
    syscall(SYS_WRITE, fd, buffer.as_ptr() as u64, buffer.len() as u64)
}

pub fn open(path: &str, flags: u64) -> i64 {
    with_cstr(path, |ptr| syscall(SYS_OPEN, ptr, flags, 0)).unwrap_or(-36)
}

pub fn close(fd: u64) -> i64 {
    syscall(SYS_CLOSE, fd, 0, 0)
}

pub fn lseek(fd: u64, offset: i64, whence: u64) -> i64 {
    syscall(SYS_LSEEK, fd, offset as u64, whence)
}

pub fn fstat(fd: u64, stat: &mut Stat) -> i64 {
    syscall(SYS_FSTAT, fd, stat as *mut Stat as u64, 0)
}

pub fn stat(path: &str, stat: &mut Stat) -> i64 {
    with_cstr(path, |ptr| syscall(SYS_STAT, ptr, stat as *mut Stat as u64, 0)).unwrap_or(-36)
}

pub fn dup2(old: u64, new: u64) -> i64 {
    syscall(SYS_DUP2, old, new, 0)
}

pub fn mkdir(path: &str) -> i64 {
    with_cstr(path, |ptr| syscall(SYS_MKDIR, ptr, 0, 0)).unwrap_or(-36)
}

pub fn unlink(path: &str) -> i64 {
    with_cstr(path, |ptr| syscall(SYS_UNLINK, ptr, 0, 0)).unwrap_or(-36)
}

/// Dizin tanımlayıcısındaki `index`. girişin adını `buffer`'a yazar; uzunluğu döndürür (0 = bitti).
pub fn readdir(fd: u64, index: u64, buffer: &mut [u8]) -> i64 {
    syscall4(SYS_READDIR, fd, index, buffer.as_mut_ptr() as u64, buffer.len() as u64)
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
    with_cstr(path, |ptr| syscall(SYS_EXECVE, ptr, 0, 0)).unwrap_or(-36)
}

/// `pid <= 0` ise herhangi bir çocuğu bekler. Çocuğun pid'ini ya da negatif hata kodunu döndürür;
/// çıkış kodu `status`'e `kod << 8` olarak yazılır.
pub fn wait4(pid: i64, status: &mut i32) -> i64 {
    syscall(SYS_WAIT4, pid as u64, status as *mut i32 as u64, 0)
}

/// Verilen çocuğu bekler ve çıkış kodunu döndürür (hata durumunda negatif hata kodu).
pub fn waitpid(pid: u64) -> i64 {
    let mut status = 0;
    let result = wait4(pid as i64, &mut status);
    if result < 0 { result } else { ((status >> 8) & 0xFF) as i64 }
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
