use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::sync::SpinLock;
use crate::syscall::{EBADF, EINVAL, EMFILE, ENOTDIR, ESPIPE};
use crate::vfs::{Errno, Resolved, Stat};
use crate::{print, tty};

const MAX_FDS: usize = 64;

pub const SEEK_SET: u32 = 0;
pub const SEEK_CUR: u32 = 1;
pub const SEEK_END: u32 = 2;

/// Bir dosya tanımlayıcısının arkasındaki nesne: dosya, konsol (ve ileride boru).
pub trait Handle: Send + Sync {
    fn read(&self, buffer: &mut [u8]) -> Result<usize, Errno>;
    fn write(&self, buffer: &[u8]) -> Result<usize, Errno>;

    fn seek(&self, _offset: i64, _whence: u32) -> Result<u64, Errno> {
        Err(ESPIPE)
    }
    fn stat(&self) -> Result<Stat, Errno> {
        Err(EBADF)
    }
    fn readdir(&self, _index: usize) -> Result<Option<String>, Errno> {
        Err(ENOTDIR)
    }
}

/// Süreç başına dosya tanımlayıcı tablosu. `fork` tabloyu kopyalar ama arkadaki nesneler paylaşılır
/// (ofset dahil), tıpkı Unix'te olduğu gibi.
#[derive(Clone, Default)]
pub struct FdTable {
    slots: Vec<Option<Arc<dyn Handle>>>,
}

impl FdTable {
    pub const fn new() -> Self {
        Self { slots: Vec::new() }
    }

    /// 0, 1 ve 2 numaralı tanımlayıcılar konsola bağlı bir tablo.
    pub fn with_console() -> Self {
        let console: Arc<dyn Handle> = Arc::new(Console);
        Self {
            slots: alloc::vec![Some(console.clone()), Some(console.clone()), Some(console)],
        }
    }

    pub fn insert(&mut self, handle: Arc<dyn Handle>) -> Result<usize, Errno> {
        if let Some(fd) = self.slots.iter().position(Option::is_none) {
            self.slots[fd] = Some(handle);
            return Ok(fd);
        }
        if self.slots.len() >= MAX_FDS {
            return Err(EMFILE);
        }
        self.slots.push(Some(handle));
        Ok(self.slots.len() - 1)
    }

    pub fn get(&self, fd: usize) -> Option<Arc<dyn Handle>> {
        self.slots.get(fd).and_then(Clone::clone)
    }

    /// Kapatılan nesneyi döndürür; son referans düşerken kilit tutulmasın diye çağıran bırakır.
    pub fn close(&mut self, fd: usize) -> Result<Arc<dyn Handle>, Errno> {
        self.slots.get_mut(fd).and_then(Option::take).ok_or(EBADF)
    }

    /// `new`, açıksa önce kapatılır. Kapatılan nesne varsa döndürülür.
    pub fn dup2(&mut self, old: usize, new: usize) -> Result<Option<Arc<dyn Handle>>, Errno> {
        let handle = self.get(old).ok_or(EBADF)?;
        if new >= MAX_FDS {
            return Err(EBADF);
        }
        if old == new {
            return Ok(None);
        }
        if self.slots.len() <= new {
            self.slots.resize(new + 1, None);
        }
        Ok(self.slots[new].replace(handle))
    }
}

/// Konsol: yazma seri porta gider, okuma TTY'den (klavye ya da seri giriş) satır satır gelir.
pub struct Console;

impl Handle for Console {
    fn read(&self, buffer: &mut [u8]) -> Result<usize, Errno> {
        Ok(tty::read(buffer))
    }

    fn write(&self, buffer: &[u8]) -> Result<usize, Errno> {
        print!("{}", String::from_utf8_lossy(buffer));
        Ok(buffer.len())
    }
}

struct FileState {
    offset: u64,
}

pub struct FileHandle {
    resolved: Resolved,
    readable: bool,
    writable: bool,
    append: bool,
    state: SpinLock<FileState>,
}

impl FileHandle {
    pub fn new(resolved: Resolved, readable: bool, writable: bool, append: bool) -> Self {
        Self {
            resolved,
            readable,
            writable,
            append,
            state: SpinLock::new(FileState { offset: 0 }),
        }
    }
}

impl Handle for FileHandle {
    fn read(&self, buffer: &mut [u8]) -> Result<usize, Errno> {
        if !self.readable {
            return Err(EBADF);
        }
        let mut state = self.state.lock();
        let count = self.resolved.fs.read(self.resolved.inode, state.offset, buffer)?;
        state.offset += count as u64;
        Ok(count)
    }

    fn write(&self, buffer: &[u8]) -> Result<usize, Errno> {
        if !self.writable {
            return Err(EBADF);
        }
        let mut state = self.state.lock();
        if self.append {
            state.offset = self.resolved.fs.stat(self.resolved.inode)?.size;
        }
        let count = self.resolved.fs.write(self.resolved.inode, state.offset, buffer)?;
        state.offset += count as u64;
        Ok(count)
    }

    fn seek(&self, offset: i64, whence: u32) -> Result<u64, Errno> {
        let mut state = self.state.lock();
        let base = match whence {
            SEEK_SET => 0,
            SEEK_CUR => state.offset as i64,
            SEEK_END => self.resolved.fs.stat(self.resolved.inode)?.size as i64,
            _ => return Err(EINVAL),
        };
        let new = base.checked_add(offset).filter(|&value| value >= 0).ok_or(EINVAL)?;
        state.offset = new as u64;
        Ok(state.offset)
    }

    fn stat(&self) -> Result<Stat, Errno> {
        self.resolved.fs.stat(self.resolved.inode)
    }

    fn readdir(&self, index: usize) -> Result<Option<String>, Errno> {
        self.resolved.fs.readdir(self.resolved.inode, index)
    }
}
