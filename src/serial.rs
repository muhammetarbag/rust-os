use core::fmt::{self, Write};

use crate::port::{inb, outb};
use crate::sync::SpinLock;

const COM1: u16 = 0x3F8;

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

    fn enable_rx_interrupt(&self) {
        unsafe { outb(self.base + 1, 0x01) };
    }

    fn read_byte(&self) -> Option<u8> {
        unsafe {
            if inb(self.base + 5) & 0x01 != 0 {
                Some(inb(self.base))
            } else {
                None
            }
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

/// Gelen baytlar için IRQ4'ü açar (PIC maskesi ayrıca açılmalı).
pub fn enable_rx_interrupt() {
    SERIAL.lock().enable_rx_interrupt();
}

/// Alım FIFO'sundaki bir baytı okur (yoksa `None`).
pub fn read_byte() -> Option<u8> {
    SERIAL.lock().read_byte()
}

/// Çıktıyı hem seri porta hem (varsa) ekran konsoluna yazar.
struct Sinks<'a>(&'a mut SerialPort);

impl Write for Sinks<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0.write_str(text)?;
        crate::fbcon::write_str(text);
        Ok(())
    }
}

pub fn _print(args: fmt::Arguments) {
    let mut serial = SERIAL.lock();
    Sinks(&mut serial).write_fmt(args).ok();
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
