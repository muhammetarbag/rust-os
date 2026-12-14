use alloc::collections::VecDeque;
use alloc::sync::Arc;

use crate::files::Handle;
use crate::poll::{POLLERR, POLLHUP, POLLIN, POLLOUT};
use crate::sync::SpinLock;
use crate::syscall::{EBADF, EPIPE};
use crate::vfs::{Errno, Kind, Stat};
use crate::waitqueue::WaitQueue;

const CAPACITY: usize = 4096;

struct PipeState {
    buffer: VecDeque<u8>,
    /// Açık okuma ucu nesnesi sayısı. Aynı nesneye `dup2`/`fork` ile birden çok tanımlayıcı
    /// bağlı olabilir; sayı yalnızca nesne düşünce azalır.
    readers: usize,
    writers: usize,
    read_generation: u64,
    write_generation: u64,
}

struct Pipe {
    state: SpinLock<PipeState>,
    /// Hem okuyucular (veri bekleyen) hem yazıcılar (yer bekleyen) burada uyur.
    waiters: WaitQueue,
}

pub struct PipeReader(Arc<Pipe>);
pub struct PipeWriter(Arc<Pipe>);

impl PipeState {
    fn read_ready(&self) -> bool {
        !self.buffer.is_empty() || self.writers == 0
    }

    fn write_ready(&self) -> bool {
        self.readers > 0 && self.buffer.len() < CAPACITY
    }

    fn record_readiness_change(&mut self, before: (bool, bool)) {
        if self.read_ready() != before.0 {
            self.read_generation = self.read_generation.wrapping_add(1);
        }
        if self.write_ready() != before.1 {
            self.write_generation = self.write_generation.wrapping_add(1);
        }
    }
}

/// (okuma ucu, yazma ucu)
pub fn create() -> (Arc<dyn Handle>, Arc<dyn Handle>) {
    let pipe = Arc::new(Pipe {
        state: SpinLock::new(PipeState {
            buffer: VecDeque::new(),
            readers: 1,
            writers: 1,
            read_generation: 0,
            write_generation: 0,
        }),
        waiters: WaitQueue::new(),
    });
    (Arc::new(PipeReader(pipe.clone())), Arc::new(PipeWriter(pipe)))
}

impl Handle for PipeReader {
    /// Veri gelene ya da tüm yazıcılar kapanana kadar bekler. 0 dönüşü dosya sonudur.
    fn read(&self, buffer: &mut [u8]) -> Result<usize, Errno> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let mut count = 0;
        let satisfied = self.0.waiters.wait_until(|| {
            let mut state = self.0.state.lock();
            let readiness = (state.read_ready(), state.write_ready());
            if !state.buffer.is_empty() {
                while count < buffer.len() {
                    match state.buffer.pop_front() {
                        Some(byte) => {
                            buffer[count] = byte;
                            count += 1;
                        }
                        None => break,
                    }
                }
                state.record_readiness_change(readiness);
                true
            } else {
                state.writers == 0
            }
        });
        if !satisfied {
            return Err(crate::syscall::EINTR); // sinyalle bölündü (0 bayt dosya sonu olurdu)
        }
        if count > 0 {
            self.0.waiters.wake_all();
            crate::poll::notify();
        }
        Ok(count)
    }

    fn write(&self, _buffer: &[u8]) -> Result<usize, Errno> {
        Err(EBADF)
    }

    fn poll_mask(&self) -> u32 {
        let state = self.0.state.lock();
        let mut mask = 0;
        if !state.buffer.is_empty() {
            mask |= POLLIN;
        }
        if state.writers == 0 {
            mask |= POLLHUP;
        }
        mask
    }

    fn poll_generation(&self) -> u64 {
        self.0.state.lock().read_generation
    }

    fn stat(&self) -> Result<Stat, Errno> {
        Ok(Stat { kind: Kind::Fifo, size: 0, mtime: 0, ino: 0, dev: 0 })
    }
}

impl Handle for PipeWriter {
    fn read(&self, _buffer: &mut [u8]) -> Result<usize, Errno> {
        Err(EBADF)
    }

    fn poll_mask(&self) -> u32 {
        let state = self.0.state.lock();
        if state.readers == 0 {
            POLLERR
        } else if state.buffer.len() < CAPACITY {
            POLLOUT
        } else {
            0
        }
    }

    fn poll_generation(&self) -> u64 {
        self.0.state.lock().write_generation
    }

    fn stat(&self) -> Result<Stat, Errno> {
        Ok(Stat { kind: Kind::Fifo, size: 0, mtime: 0, ino: 0, dev: 0 })
    }

    /// Tamamı yazılana kadar bekler. Okuyucu kalmadıysa `EPIPE` döner ve yazana SIGPIPE gönderilir.
    fn write(&self, buffer: &[u8]) -> Result<usize, Errno> {
        let mut written = 0;
        let mut broken = false;
        while written < buffer.len() && !broken {
            let satisfied = self.0.waiters.wait_until(|| {
                let mut state = self.0.state.lock();
                if state.readers == 0 {
                    broken = true;
                    return true;
                }
                let room = CAPACITY - state.buffer.len();
                if room == 0 {
                    return false;
                }
                let count = room.min(buffer.len() - written);
                let readiness = (state.read_ready(), state.write_ready());
                state.buffer.extend(&buffer[written..written + count]);
                state.record_readiness_change(readiness);
                written += count;
                true
            });
            self.0.waiters.wake_all();
            crate::poll::notify();
            if !satisfied {
                break; // sinyalle bölündü: o ana kadar yazılanı döndür
            }
        }
        if broken {
            crate::scheduler::raise_signal_self(crate::scheduler::SIGPIPE); // varsayılan eylem: sonlandır
        }
        if broken && written == 0 { Err(EPIPE) } else { Ok(written) }
    }
}

impl Drop for PipeReader {
    fn drop(&mut self) {
        let mut state = self.0.state.lock();
        let readiness = (state.read_ready(), state.write_ready());
        state.readers -= 1;
        state.record_readiness_change(readiness);
        drop(state);
        self.0.waiters.wake_all();
        crate::poll::notify();
    }
}

impl Drop for PipeWriter {
    fn drop(&mut self) {
        let mut state = self.0.state.lock();
        let readiness = (state.read_ready(), state.write_ready());
        state.writers -= 1;
        state.record_readiness_change(readiness);
        drop(state);
        self.0.waiters.wake_all();
        crate::poll::notify();
    }
}
