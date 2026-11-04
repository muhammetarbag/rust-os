//! Grafik çerçeve tamponunda metin konsolu: 8x8 bit eşlemli font (2 kat büyütülmüş), sabit renkler,
//! imleç yok, taşınca yukarı kayar. Seri konsola giden her çıktı buraya da yansıtılır.

use font8x8::legacy::BASIC_LEGACY;

use crate::boot;
use crate::sync::SpinLock;

const SCALE: usize = 2;
const CELL: usize = 8 * SCALE;
const TAB_WIDTH: usize = 8;
const FOREGROUND: (u8, u8, u8) = (0xE0, 0xE0, 0xE0);
const BACKGROUND: (u8, u8, u8) = (0x00, 0x00, 0x18);

struct Console {
    base: *mut u8,
    pitch: usize,
    columns: usize,
    rows: usize,
    column: usize,
    row: usize,
    foreground: u32,
    background: u32,
}

unsafe impl Send for Console {}

static CONSOLE: SpinLock<Option<Console>> = SpinLock::new(None);

fn pack(color: (u8, u8, u8), red_shift: u8, green_shift: u8, blue_shift: u8) -> u32 {
    ((color.0 as u32) << red_shift) | ((color.1 as u32) << green_shift) | ((color.2 as u32) << blue_shift)
}

/// Çerçeve tamponu varsa konsolu başlatır ve ekranı temizler. Yalnızca 32 bit/piksel desteklenir.
pub fn init() {
    let Some(framebuffer) = boot::framebuffer() else {
        return;
    };
    if framebuffer.bits_per_pixel != 32 {
        return;
    }
    let mut console = Console {
        base: framebuffer.address,
        pitch: framebuffer.pitch,
        columns: framebuffer.width / CELL,
        rows: framebuffer.height / CELL,
        column: 0,
        row: 0,
        foreground: pack(FOREGROUND, framebuffer.red_shift, framebuffer.green_shift, framebuffer.blue_shift),
        background: pack(BACKGROUND, framebuffer.red_shift, framebuffer.green_shift, framebuffer.blue_shift),
    };
    if console.columns == 0 || console.rows == 0 {
        return;
    }
    console.clear(framebuffer.height);
    *CONSOLE.lock() = Some(console);
}

/// Panic sırasında, kilidi tutan kodun bir daha çalışmayacağı durumlar için.
pub unsafe fn force_unlock() {
    unsafe { CONSOLE.force_unlock() };
}

pub fn write_str(text: &str) {
    if let Some(console) = CONSOLE.lock().as_mut() {
        for byte in text.bytes() {
            console.put(byte);
        }
    }
}

impl Console {
    fn put_pixel(&self, x: usize, y: usize, color: u32) {
        unsafe { (self.base.add(y * self.pitch + x * 4) as *mut u32).write_volatile(color) };
    }

    fn clear(&mut self, height: usize) {
        for y in 0..height {
            for x in 0..self.pitch / 4 {
                unsafe { (self.base.add(y * self.pitch + x * 4) as *mut u32).write_volatile(self.background) };
            }
        }
    }

    fn draw(&self, character: u8) {
        let glyph = BASIC_LEGACY[(character & 0x7F) as usize];
        let (left, top) = (self.column * CELL, self.row * CELL);
        for (glyph_row, bits) in glyph.iter().enumerate() {
            for glyph_column in 0..8 {
                let color = if bits & (1 << glyph_column) != 0 { self.foreground } else { self.background };
                for dy in 0..SCALE {
                    for dx in 0..SCALE {
                        self.put_pixel(left + glyph_column * SCALE + dx, top + glyph_row * SCALE + dy, color);
                    }
                }
            }
        }
    }

    fn new_line(&mut self) {
        self.column = 0;
        if self.row + 1 < self.rows {
            self.row += 1;
            return;
        }
        // Son satırdayız: tüm metin bir hücre yüksekliği kadar yukarı kayar, alttaki satır temizlenir.
        let used = self.rows * CELL;
        unsafe { core::ptr::copy(self.base.add(CELL * self.pitch), self.base, (used - CELL) * self.pitch) };
        for y in used - CELL..used {
            for x in 0..self.pitch / 4 {
                unsafe { (self.base.add(y * self.pitch + x * 4) as *mut u32).write_volatile(self.background) };
            }
        }
    }

    fn put(&mut self, byte: u8) {
        match byte {
            b'\n' => self.new_line(),
            b'\r' => self.column = 0,
            0x08 => self.column = self.column.saturating_sub(1),
            b'\t' => {
                let target = (self.column / TAB_WIDTH + 1) * TAB_WIDTH;
                while self.column < target.min(self.columns) {
                    self.draw(b' ');
                    self.column += 1;
                }
            }
            0x20..=0x7E => {
                if self.column >= self.columns {
                    self.new_line();
                }
                self.draw(byte);
                self.column += 1;
            }
            _ => {}
        }
    }
}
