use core::arch::asm;
use core::fmt::{self, Write};

use crate::sync::SpinLock;

const COM1: u16 = 0x3F8;

unsafe fn outb(port: u16, value: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags)) };
}

unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    unsafe { asm!("in al, dx", out("al") value, in("dx") port, options(nomem, nostack, preserves_flags)) };
    value
}

pub struct SerialPort {
    base: u16,
}

impl SerialPort {
    const fn new(base: u16) -> Self {
        Self { base }
    }

    fn init(&self) {
        unsafe {
            outb(self.base + 1, 0x00); // kesmeleri kapat
            outb(self.base + 3, 0x80); // DLAB: bölücü yazmaçlarına eriş
            outb(self.base, 0x01); // bölücü düşük bayt: 115200 baud
            outb(self.base + 1, 0x00); // bölücü yüksek bayt
            outb(self.base + 3, 0x03); // 8 bit, eşlik yok, 1 stop biti
            outb(self.base + 2, 0xC7); // FIFO açık, temizle, 14 baytlık eşik
            outb(self.base + 4, 0x0B); // DTR, RTS, OUT2
        }
    }

    fn write_byte(&self, byte: u8) {
        unsafe {
            while inb(self.base + 5) & 0x20 == 0 {}
            outb(self.base, byte);
        }
    }
}

impl Write for SerialPort {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for byte in s.bytes() {
            self.write_byte(byte);
        }
        Ok(())
    }
}

static SERIAL: SpinLock<SerialPort> = SpinLock::new(SerialPort::new(COM1));

pub fn init() {
    SERIAL.lock().init();
}

pub fn _print(args: fmt::Arguments) {
    SERIAL.lock().write_fmt(args).ok();
}

pub unsafe fn force_unlock() {
    unsafe { SERIAL.force_unlock() };
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => ($crate::serial::_print(format_args!($($arg)*)));
}

#[macro_export]
macro_rules! println {
    () => ($crate::print!("\n"));
    ($($arg:tt)*) => ($crate::print!("{}\n", format_args!($($arg)*)));
}
