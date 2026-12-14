//! Text console for the framebuffer with ANSI/VT100 cursor and color support.

use core::sync::atomic::{AtomicU16, Ordering};

use alloc::vec;
use alloc::vec::Vec;
use font8x8::legacy::BASIC_LEGACY;

use crate::boot;
use crate::sync::SpinLock;

const SCALE: usize = 2;
const CELL: usize = 8 * SCALE;
const TAB_WIDTH: usize = 8;
const DEFAULT_COLUMNS: u64 = 80;
const DEFAULT_ROWS: u64 = 25;
const MAX_COLUMNS: usize = 256;
const MAX_ROWS: usize = 160;
const MAX_CELLS: usize = MAX_COLUMNS * MAX_ROWS;
const ANSI_PALETTE: [(u8, u8, u8); 16] = [
    (0, 0, 0),
    (205, 0, 0),
    (0, 205, 0),
    (205, 205, 0),
    (0, 0, 238),
    (205, 0, 205),
    (0, 205, 205),
    (229, 229, 229),
    (127, 127, 127),
    (255, 0, 0),
    (0, 255, 0),
    (255, 255, 0),
    (92, 92, 255),
    (255, 0, 255),
    (0, 255, 255),
    (255, 255, 255),
];

static COLUMNS: AtomicU16 = AtomicU16::new(DEFAULT_COLUMNS as u16);
static ROWS: AtomicU16 = AtomicU16::new(DEFAULT_ROWS as u16);

#[derive(Clone, Copy)]
struct Cell {
    character: u8,
    foreground: u8,
    background: u8,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Parser {
    Text,
    Escape,
    Csi,
}

struct Console {
    base: *mut u8,
    pitch: usize,
    columns: usize,
    rows: usize,
    column: usize,
    row: usize,
    foreground: u8,
    background: u8,
    palette: [u32; 16],
    cells: [Cell; MAX_CELLS],
    parser: Parser,
    parameters: Vec<u8>,
    private: bool,
    cursor_visible: bool,
    saved_cursor: (usize, usize),
}

unsafe impl Send for Console {}

static CONSOLE: SpinLock<Option<Console>> = SpinLock::new(None);

fn pack(color: (u8, u8, u8), red_shift: u8, green_shift: u8, blue_shift: u8) -> u32 {
    ((color.0 as u32) << red_shift)
        | ((color.1 as u32) << green_shift)
        | ((color.2 as u32) << blue_shift)
}

/// Returns the framebuffer's terminal dimensions without taking its rendering lock.
pub fn dimensions() -> (u16, u16) {
    (
        ROWS.load(Ordering::Relaxed),
        COLUMNS.load(Ordering::Relaxed),
    )
}

/// Initializes the framebuffer console if a supported framebuffer is available.
pub fn init() {
    let Some(framebuffer) = boot::framebuffer() else {
        return;
    };
    if framebuffer.bits_per_pixel != 32 {
        return;
    }
    let columns = (framebuffer.width / CELL).min(MAX_COLUMNS);
    let rows = (framebuffer.height / CELL).min(MAX_ROWS);
    if columns == 0 || rows == 0 {
        return;
    }
    let palette = ANSI_PALETTE.map(|color| {
        pack(
            color,
            framebuffer.red_shift,
            framebuffer.green_shift,
            framebuffer.blue_shift,
        )
    });
    let console = Console {
        base: framebuffer.address,
        pitch: framebuffer.pitch,
        columns,
        rows,
        column: 0,
        row: 0,
        foreground: 7,
        background: 0,
        palette,
        cells: [Cell {
            character: b' ',
            foreground: 7,
            background: 0,
        }; MAX_CELLS],
        parser: Parser::Text,
        parameters: Vec::new(),
        private: false,
        cursor_visible: true,
        saved_cursor: (0, 0),
    };
    COLUMNS.store(columns as u16, Ordering::Relaxed);
    ROWS.store(rows as u16, Ordering::Relaxed);
    crate::tty::set_console_dimensions(rows as u16, columns as u16);
    console.refresh();
    *CONSOLE.lock() = Some(console);
}

/// Unlocks the framebuffer console after a panic in code that held its lock.
pub unsafe fn force_unlock() {
    unsafe { CONSOLE.force_unlock() };
}

/// Writes terminal text and ANSI/VT100 control sequences to the framebuffer.
pub fn write_str(text: &str) {
    if let Some(console) = CONSOLE.lock().as_mut() {
        for byte in text.bytes() {
            console.consume(byte);
        }
    }
}

impl Console {
    fn pixel(&self, x: usize, y: usize, color: u32) {
        unsafe {
            (self.base.add(y * self.pitch + x * 4) as *mut u32).write_volatile(color);
        }
    }

    fn render_cell(&self, index: usize) {
        let cell = self.cells[index];
        let column = index % self.columns;
        let row = index / self.columns;
        let left = column * CELL;
        let top = row * CELL;
        let glyph = BASIC_LEGACY[(cell.character & 0x7f) as usize];
        for (glyph_row, bits) in glyph.iter().enumerate() {
            for glyph_column in 0..8 {
                let mut color = if bits & (1 << glyph_column) != 0 {
                    self.palette[cell.foreground as usize]
                } else {
                    self.palette[cell.background as usize]
                };
                if self.cursor_visible && row == self.row && column == self.column && glyph_row == 7
                {
                    color = self.palette[15];
                }
                for dy in 0..SCALE {
                    for dx in 0..SCALE {
                        self.pixel(
                            left + glyph_column * SCALE + dx,
                            top + glyph_row * SCALE + dy,
                            color,
                        );
                    }
                }
            }
        }
    }

    fn refresh(&self) {
        for index in 0..self.cell_count() {
            self.render_cell(index);
        }
    }

    fn cell_count(&self) -> usize {
        self.rows * self.columns
    }

    fn redraw_cursor(&self, old: (usize, usize)) {
        let old_index = old.1 * self.columns + old.0;
        if old_index < self.cell_count() {
            self.render_cell(old_index);
        }
        self.render_cell(self.row * self.columns + self.column);
    }

    fn blank(&mut self, index: usize) {
        self.cells[index] = Cell {
            character: b' ',
            foreground: self.foreground,
            background: self.background,
        };
    }

    fn scroll(&mut self) {
        let count = self.cell_count();
        self.cells.copy_within(self.columns..count, 0);
        for index in count - self.columns..count {
            self.blank(index);
        }
        self.row = self.rows - 1;
        let used = self.rows * CELL;
        unsafe {
            core::ptr::copy(
                self.base.add(CELL * self.pitch),
                self.base,
                (used - CELL) * self.pitch,
            );
        }
        for index in count - self.columns..count {
            self.render_cell(index);
        }
    }

    fn newline(&mut self) {
        let old_index = self.row * self.columns + self.column.min(self.columns - 1);
        self.column = 0;
        if self.row + 1 == self.rows {
            self.scroll();
        } else {
            self.row += 1;
            self.render_cell(old_index);
            self.render_cell(self.row * self.columns);
        }
    }

    fn put_character(&mut self, character: u8) {
        if self.column >= self.columns {
            self.newline();
        }
        let index = self.row * self.columns + self.column;
        self.cells[index] = Cell {
            character,
            foreground: self.foreground,
            background: self.background,
        };
        if self.column + 1 < self.columns {
            self.column += 1;
        } else {
            self.column = self.columns;
        }
        self.render_cell(index);
        if self.column < self.columns {
            self.render_cell(self.row * self.columns + self.column);
        }
    }

    fn consume(&mut self, byte: u8) {
        match self.parser {
            Parser::Text => self.consume_text(byte),
            Parser::Escape => {
                if byte == b'[' {
                    self.parser = Parser::Csi;
                    self.parameters.clear();
                    self.private = false;
                } else {
                    self.parser = Parser::Text;
                }
            }
            Parser::Csi => {
                if byte == b'?' && self.parameters.is_empty() {
                    self.private = true;
                } else if byte.is_ascii_digit() || byte == b';' {
                    if self.parameters.len() < 32 {
                        self.parameters.push(byte);
                    }
                } else if (0x40..=0x7e).contains(&byte) {
                    self.execute_csi(byte);
                    self.parser = Parser::Text;
                } else {
                    self.parser = Parser::Text;
                }
            }
        }
    }

    fn consume_text(&mut self, byte: u8) {
        match byte {
            0x1b => self.parser = Parser::Escape,
            b'\n' => self.newline(),
            b'\r' => {
                let old = (self.column, self.row);
                self.column = 0;
                self.redraw_cursor(old);
            }
            0x08 => {
                let old = (self.column, self.row);
                self.column = self.column.saturating_sub(1);
                self.redraw_cursor(old);
            }
            b'\t' => {
                let next = (self.column / TAB_WIDTH + 1) * TAB_WIDTH;
                while self.column < next.min(self.columns) {
                    self.put_character(b' ');
                }
            }
            0x20..=0x7e => self.put_character(byte),
            _ => {}
        }
    }

    fn params(&self) -> Vec<usize> {
        if self.parameters.is_empty() {
            return vec![0];
        }
        self.parameters
            .split(|&byte| byte == b';')
            .map(|part| {
                part.iter().fold(0usize, |value, byte| {
                    value
                        .saturating_mul(10)
                        .saturating_add(usize::from(byte - b'0'))
                })
            })
            .collect()
    }

    fn param(params: &[usize], index: usize, default: usize) -> usize {
        params
            .get(index)
            .copied()
            .filter(|&value| value != 0)
            .unwrap_or(default)
    }

    fn execute_csi(&mut self, command: u8) {
        let params = self.params();
        let amount = Self::param(&params, 0, 1);
        let old = (self.column.min(self.columns - 1), self.row);
        if self.private && (command == b'h' || command == b'l') && params.first() == Some(&25) {
            self.cursor_visible = command == b'h';
        } else if !self.private {
            match command {
                b'A' => self.row = self.row.saturating_sub(amount),
                b'B' => self.row = (self.row + amount).min(self.rows - 1),
                b'C' => self.column = (self.column + amount).min(self.columns - 1),
                b'D' => self.column = self.column.saturating_sub(amount),
                b'H' | b'f' => {
                    self.row = Self::param(&params, 0, 1)
                        .saturating_sub(1)
                        .min(self.rows - 1);
                    self.column = Self::param(&params, 1, 1)
                        .saturating_sub(1)
                        .min(self.columns - 1);
                }
                b'J' => self.erase_display(params.first().copied().unwrap_or(0)),
                b'K' => self.erase_line(params.first().copied().unwrap_or(0)),
                b'm' => self.set_colors(&params),
                b's' => self.saved_cursor = (self.column, self.row),
                b'u' => {
                    self.column = self.saved_cursor.0.min(self.columns - 1);
                    self.row = self.saved_cursor.1.min(self.rows - 1);
                }
                _ => {}
            }
        }
        self.refresh();
        self.redraw_cursor(old);
    }

    fn erase_display(&mut self, mode: usize) {
        let cursor = self.row * self.columns + self.column.min(self.columns - 1);
        match mode {
            0 => {
                for index in cursor..self.cell_count() {
                    self.blank(index);
                }
            }
            1 => {
                for index in 0..=cursor {
                    self.blank(index);
                }
            }
            2 | 3 => {
                for index in 0..self.cell_count() {
                    self.blank(index);
                }
            }
            _ => {}
        }
    }

    fn erase_line(&mut self, mode: usize) {
        let start = self.row * self.columns;
        let column = self.column.min(self.columns - 1);
        let range = match mode {
            0 => column..self.columns,
            1 => 0..column + 1,
            2 => 0..self.columns,
            _ => return,
        };
        for column in range {
            self.blank(start + column);
        }
    }

    fn set_colors(&mut self, params: &[usize]) {
        for &code in params {
            match code {
                0 => {
                    self.foreground = 7;
                    self.background = 0;
                }
                1 => self.foreground = (self.foreground % 8) + 8,
                22 => self.foreground %= 8,
                30..=37 => self.foreground = (code - 30) as u8,
                39 => self.foreground = 7,
                40..=47 => self.background = (code - 40) as u8,
                49 => self.background = 0,
                90..=97 => self.foreground = (code - 90 + 8) as u8,
                100..=107 => self.background = (code - 100 + 8) as u8,
                _ => {}
            }
        }
    }
}
