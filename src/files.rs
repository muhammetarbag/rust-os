use core::sync::atomic::{AtomicU64, Ordering};

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::sync::Mutex;
use crate::syscall::{EACCES, EBADF, EINVAL, EMFILE, ENODEV, ENOTDIR, ENOTSOCK, ENOTTY, ESPIPE};
use crate::tty;
use crate::vfs::{Errno, Kind, Resolved, Stat};

const MAX_FDS: usize = 256;
pub const O_NONBLOCK: u64 = 0o4000;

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
    fn mmap_backing(&self) -> Result<Resolved, Errno> {
        Err(ENODEV)
    }
    fn readdir(&self, _index: usize) -> Result<Option<String>, Errno> {
        Err(ENOTDIR)
    }
    /// Linux `getdents64` biçiminde (en çok `max` baytlık) dizin girişleri; boş dönüş = bitti.
    fn getdents(&self, _max: usize) -> Result<Vec<u8>, Errno> {
        Err(ENOTDIR)
    }
    /// `ftruncate`: yalnızca yazma için açılmış normal dosyalar.
    fn set_size(&self, _size: u64) -> Result<(), Errno> {
        Err(EINVAL)
    }
    /// `futimens`: açık dosyanın değişiklik zamanı.
    fn set_mtime(&self, _seconds: u64) -> Result<(), Errno> {
        Err(EINVAL)
    }
    /// `fsync`: bu nesnenin bağlı olduğu dosya sistemindeki bekleyen yazmaları kalıcı yapar (varsayılan: yapacak bir şey yok).
    fn sync(&self) -> Result<(), Errno> {
        Ok(())
    }
    /// Terminal mi? (`isatty`, `ioctl` için)
    fn is_tty(&self) -> bool {
        false
    }
    fn ioctl(&self, _request: u64, _input: Option<&[u8]>) -> Result<Option<Vec<u8>>, Errno> {
        Err(ENOTTY)
    }
    fn status_flags(&self) -> u64 {
        2
    }
    fn set_status_flags(&self, _flags: u64) -> Result<(), Errno> {
        Ok(())
    }
    /// `poll`/`select` için anlık hazır olma durumu (`POLLIN`, `POLLOUT`, `POLLHUP`, `POLLERR`); durumu değiştiren her yer
    /// `poll::notify()` çağırmalıdır. Varsayılan: normal dosyalar gibi her zaman okunabilir ve yazılabilir.
    fn poll_mask(&self) -> u32 {
        crate::poll::POLLIN | crate::poll::POLLOUT
    }
    fn poll_generation(&self) -> u64 {
        0
    }

    // Soket işlemleri: yalnızca ağ soketleri uygular, diğer nesneler `ENOTSOCK` döndürür.
    fn bind(&self, _port: u16) -> Result<(), Errno> {
        Err(ENOTSOCK)
    }
    fn send_to(&self, _ip: [u8; 4], _port: u16, _data: &[u8]) -> Result<usize, Errno> {
        Err(ENOTSOCK)
    }
    /// (alınan bayt, gönderenin IP adresi, gönderenin portu)
    fn recv_from(&self, _buffer: &mut [u8]) -> Result<(usize, [u8; 4], u16), Errno> {
        Err(ENOTSOCK)
    }
    /// `SO_RCVTIMEO`: bloklayan alma çağrıları bu kadar vuruştan sonra `EAGAIN` döner (0 = sınırsız).
    fn set_recv_timeout(&self, _ticks: u64) -> Result<(), Errno> {
        Err(ENOTSOCK)
    }
    // TCP soketleri
    fn connect(&self, _ip: [u8; 4], _port: u16) -> Result<(), Errno> {
        Err(ENOTSOCK)
    }
    fn listen(&self, _backlog: usize) -> Result<(), Errno> {
        Err(ENOTSOCK)
    }
    /// (yeni bağlantı soketi, karşı tarafın IP adresi, portu)
    fn accept(&self) -> Result<(Arc<dyn Handle>, [u8; 4], u16), Errno> {
        Err(ENOTSOCK)
    }
    /// 0: okuma, 1: yazma, 2: ikisi
    fn shutdown(&self, _how: u32) -> Result<(), Errno> {
        Err(ENOTSOCK)
    }
    fn unix_bind(&self, _path: &str) -> Result<(), Errno> {
        Err(ENOTSOCK)
    }
    fn unix_connect(&self, _path: &str) -> Result<(), Errno> {
        Err(ENOTSOCK)
    }
    fn unix_listen(&self, _backlog: usize) -> Result<(), Errno> {
        Err(ENOTSOCK)
    }
    fn unix_accept(&self) -> Result<Arc<dyn Handle>, Errno> {
        Err(ENOTSOCK)
    }
    fn unix_send_to(&self, _path: &str, _data: &[u8]) -> Result<usize, Errno> {
        Err(ENOTSOCK)
    }
    fn unix_recv_from(&self, _buffer: &mut [u8]) -> Result<(usize, Option<String>), Errno> {
        Err(ENOTSOCK)
    }
    fn is_unix_socket(&self) -> bool {
        false
    }
    fn as_epoll(&self) -> Option<&crate::poll::Epoll> {
        None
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
        let console: Arc<dyn Handle> = Arc::new(Console::new());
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

    pub fn len(&self) -> usize {
        self.slots.iter().filter(|slot| slot.is_some()).count()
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
pub struct Console {
    flags: AtomicU64,
}

impl Console {
    pub fn new() -> Self {
        Self {
            flags: AtomicU64::new(2),
        }
    }
}

impl Handle for Console {
    fn read(&self, buffer: &mut [u8]) -> Result<usize, Errno> {
        tty::read(buffer, self.status_flags() & O_NONBLOCK != 0)
    }

    fn poll_mask(&self) -> u32 {
        tty::poll_mask()
    }

    fn write(&self, buffer: &[u8]) -> Result<usize, Errno> {
        tty::write_console(buffer);
        Ok(buffer.len())
    }

    fn stat(&self) -> Result<Stat, Errno> {
        Ok(Stat {
            kind: Kind::Char,
            size: 0,
            mtime: 0,
            ino: 0,
            dev: 0,
        })
    }

    fn is_tty(&self) -> bool {
        true
    }

    fn ioctl(&self, request: u64, input: Option<&[u8]>) -> Result<Option<Vec<u8>>, Errno> {
        tty::console_ioctl(request, input)
    }

    fn status_flags(&self) -> u64 {
        self.flags.load(Ordering::Relaxed)
    }

    fn set_status_flags(&self, flags: u64) -> Result<(), Errno> {
        self.flags.store(flags, Ordering::Relaxed);
        Ok(())
    }
}

struct FileState {
    offset: u64,
    /// `getdents` için bir sonraki dizin girişinin sırası.
    dir_index: usize,
}

pub struct FileHandle {
    resolved: Resolved,
    readable: bool,
    writable: bool,
    append: bool,
    flags: AtomicU64,
    state: Mutex<FileState>,
}

impl FileHandle {
    pub fn new(
        resolved: Resolved,
        readable: bool,
        writable: bool,
        append: bool,
        flags: u64,
    ) -> Self {
        Self {
            resolved,
            readable,
            writable,
            append,
            flags: AtomicU64::new(flags),
            state: Mutex::new(FileState {
                offset: 0,
                dir_index: 0,
            }),
        }
    }
}

impl Handle for FileHandle {
    fn read(&self, buffer: &mut [u8]) -> Result<usize, Errno> {
        if !self.readable {
            return Err(EBADF);
        }
        let mut state = self.state.lock();
        let count = self
            .resolved
            .fs
            .read(self.resolved.inode, state.offset, buffer)?;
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
        let count = self
            .resolved
            .fs
            .write(self.resolved.inode, state.offset, buffer)?;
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
        let new = base
            .checked_add(offset)
            .filter(|&value| value >= 0)
            .ok_or(EINVAL)?;
        state.offset = new as u64;
        Ok(state.offset)
    }

    fn stat(&self) -> Result<Stat, Errno> {
        self.resolved.stat()
    }

    fn mmap_backing(&self) -> Result<Resolved, Errno> {
        if !self.readable {
            return Err(EACCES);
        }
        if self.resolved.stat()?.kind != Kind::File {
            return Err(ENODEV);
        }
        Ok(self.resolved.clone())
    }

    fn sync(&self) -> Result<(), Errno> {
        self.resolved.fs.sync()
    }

    fn status_flags(&self) -> u64 {
        self.flags.load(Ordering::Relaxed)
    }

    fn set_status_flags(&self, flags: u64) -> Result<(), Errno> {
        self.flags.store(flags, Ordering::Relaxed);
        Ok(())
    }

    fn set_size(&self, size: u64) -> Result<(), Errno> {
        if !self.writable {
            return Err(EBADF);
        }
        self.resolved.fs.set_size(self.resolved.inode, size)
    }

    fn set_mtime(&self, seconds: u64) -> Result<(), Errno> {
        self.resolved.fs.set_mtime(self.resolved.inode, seconds)
    }

    fn readdir(&self, index: usize) -> Result<Option<String>, Errno> {
        self.resolved.fs.readdir(self.resolved.inode, index)
    }

    fn getdents(&self, max: usize) -> Result<Vec<u8>, Errno> {
        let mut state = self.state.lock();
        let mut data = Vec::new();
        while let Some(name) = self
            .resolved
            .fs
            .readdir(self.resolved.inode, state.dir_index)?
        {
            // struct linux_dirent64: ino(8) off(8) reclen(2) type(1) name(NUL'lu), 8 bayta hizalı.
            let record_length = (19 + name.len() + 1).next_multiple_of(8);
            if data.len() + record_length > max {
                break;
            }
            state.dir_index += 1;
            data.extend_from_slice(&(state.dir_index as u64 + 1).to_le_bytes());
            data.extend_from_slice(&(state.dir_index as u64).to_le_bytes());
            data.extend_from_slice(&(record_length as u16).to_le_bytes());
            data.push(0); // d_type: DT_UNKNOWN
            data.extend_from_slice(name.as_bytes());
            data.resize(data.len() + record_length - 19 - name.len(), 0);
        }
        Ok(data)
    }
}
