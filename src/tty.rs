use core::sync::atomic::{AtomicU64, Ordering};

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::{print, scheduler};
use crate::sync::SpinLock;
use crate::waitqueue::WaitQueue;

const CTRL_C: u8 = 0x03;
const CTRL_Z: u8 = 0x1A;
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
static FOREGROUND: AtomicU64 = AtomicU64::new(0);

/// Klavyeden ya da seri porttan gelen bir karakteri satır disiplininden geçirir (kesme bağlamında çağrılır):
/// satır düzenleme (Backspace), echo, Enter ile satırı okuyuculara açma, Ctrl-D ile dosya sonu.
pub fn input(byte: u8) {
    let byte = if byte == b'\r' { b'\n' } else { byte };
    let mut woke = false;
    let mut interrupt = false;
    let mut suspend = false;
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
                // Yazılmakta olan satır iptal edilir; ön plan süreç grubuna SIGINT gider (aşağıda, kilit dışında).
                tty.line.clear();
                print!("^C\n");
                interrupt = true;
                if FOREGROUND.load(Ordering::Relaxed) == 0 {
                    // Çalışan iş yok (kabuk istemde): boş satır gönderilir, kabuk yeni istem basar.
                    tty.ready.push_back(b'\n');
                    woke = true;
                }
            }
            CTRL_Z => {
                // Ön plan grubu durdurulur (SIGTSTP). İş yoksa (kabuk istemde) yok sayılır.
                print!("^Z\n");
                if FOREGROUND.load(Ordering::Relaxed) != 0 {
                    tty.line.clear();
                    suspend = true;
                }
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
    if interrupt {
        let foreground = FOREGROUND.load(Ordering::Relaxed);
        if foreground != 0 {
            scheduler::send_signal_group(foreground, scheduler::SIGINT);
        }
    }
    if suspend {
        let foreground = FOREGROUND.load(Ordering::Relaxed);
        if foreground != 0 {
            scheduler::send_signal_group(foreground, scheduler::SIGTSTP);
        }
    }
    if woke {
        READERS.wake_all();
        crate::poll::notify();
    }
}

/// Terminalin ön plan süreç grubunu ayarlar (0 = yok). Ctrl-C yalnızca bu gruba SIGINT gönderir;
/// kabuk, komut çalıştırırken grubu ayarlar, istem beklerken 0'a çeker.
pub fn set_foreground(pgid: u64) {
    FOREGROUND.store(pgid, Ordering::Relaxed);
}

/// Bir satır (ya da dosya sonu) hazır olana kadar bekler; en çok `buffer.len()` bayt döndürür.
/// `Ok(0)` dosya sonudur; sinyalle bölünürse `EINTR`.
pub fn read(buffer: &mut [u8]) -> Result<usize, crate::vfs::Errno> {
    if buffer.is_empty() {
        return Ok(0);
    }
    let mut count = 0;
    let satisfied = READERS.wait_until(|| {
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
    if satisfied { Ok(count) } else { Err(crate::syscall::EINTR) }
}

/// `poll`: okunacak satır ya da dosya sonu var mı (yazma hep mümkün).
pub fn poll_mask() -> u32 {
    let tty = TTY.lock();
    let readable = !tty.ready.is_empty() || tty.eof;
    crate::poll::POLLOUT | if readable { crate::poll::POLLIN } else { 0 }
}
