use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::print;
use crate::sync::SpinLock;
use crate::waitqueue::WaitQueue;

const CTRL_C: u8 = 0x03;
const CTRL_D: u8 = 0x04;
const BACKSPACE: u8 = 0x08;
const DELETE: u8 = 0x7F;
const MAX_LINE: usize = 1024;

struct TtyState {
    /// Henüz Enter ile onaylanmamış, düzenlenebilir satır.
    line: Vec<u8>,
    /// Okunmaya hazır baytlar.
    ready: VecDeque<u8>,
    /// Ctrl-D ile boş satırda dosya sonu istendi; bir sonraki `read` 0 döndürür.
    eof: bool,
}

static TTY: SpinLock<TtyState> = SpinLock::new(TtyState {
    line: Vec::new(),
    ready: VecDeque::new(),
    eof: false,
});
static READERS: WaitQueue = WaitQueue::new();

/// Klavyeden ya da seri porttan gelen bir karakteri satır disiplininden geçirir (kesme bağlamında çağrılır):
/// satır düzenleme (Backspace), echo, Enter ile satırı okuyuculara açma, Ctrl-D ile dosya sonu.
pub fn input(byte: u8) {
    let byte = if byte == b'\r' { b'\n' } else { byte };
    let mut woke = false;
    {
        let mut tty = TTY.lock();
        match byte {
            b'\n' => {
                tty.line.push(b'\n');
                let line = core::mem::take(&mut tty.line);
                tty.ready.extend(line);
                print!("\n");
                woke = true;
            }
            BACKSPACE | DELETE => {
                if tty.line.pop().is_some() {
                    print!("\x08 \x08");
                }
            }
            CTRL_D => {
                if tty.line.is_empty() {
                    tty.eof = true;
                } else {
                    let line = core::mem::take(&mut tty.line);
                    tty.ready.extend(line);
                }
                woke = true;
            }
            CTRL_C => {
                // Sinyal altyapısı yok: şimdilik yalnızca yazılmakta olan satırı iptal eder.
                tty.line.clear();
                print!("^C\n");
            }
            0x20..=0x7E | b'\t' => {
                if tty.line.len() < MAX_LINE {
                    tty.line.push(byte);
                    print!("{}", byte as char);
                }
            }
            _ => {}
        }
    }
    if woke {
        READERS.wake_all();
    }
}

/// Bir satır (ya da dosya sonu) hazır olana kadar bekler; en çok `buffer.len()` bayt döndürür.
/// 0 dönüşü dosya sonudur.
pub fn read(buffer: &mut [u8]) -> usize {
    if buffer.is_empty() {
        return 0;
    }
    let mut count = 0;
    READERS.wait_until(|| {
        let mut tty = TTY.lock();
        if !tty.ready.is_empty() {
            while count < buffer.len() {
                match tty.ready.pop_front() {
                    Some(byte) => {
                        buffer[count] = byte;
                        count += 1;
                        if byte == b'\n' {
                            break;
                        }
                    }
                    None => break,
                }
            }
            true
        } else if tty.eof {
            tty.eof = false;
            true
        } else {
            false
        }
    });
    count
}
