use alloc::string::String;
use alloc::vec::Vec;

use crate::initrd::{self, TarEntry};
use crate::syscall::{EISDIR, ENOENT, ENOTDIR};
use crate::vfs::{Errno, Filesystem, InodeId, Kind, Stat};

/// initrd.tar'ın salt okunur, düz (tek dizinli) görünümü. i-node 0 kök dizin, `n + 1` ise n. dosyadır.
pub struct TarFs {
    entries: Vec<TarEntry>,
}

impl TarFs {
    pub fn from_initrd() -> Self {
        Self { entries: initrd::entries() }
    }

    fn file(&self, inode: InodeId) -> Result<&TarEntry, Errno> {
        if inode == 0 {
            return Err(EISDIR);
        }
        self.entries.get(inode as usize - 1).ok_or(ENOENT)
    }
}

impl Filesystem for TarFs {
    fn root(&self) -> InodeId {
        0
    }

    fn lookup(&self, dir: InodeId, name: &str) -> Result<InodeId, Errno> {
        if dir != 0 {
            return Err(ENOTDIR);
        }
        self.entries.iter().position(|entry| entry.name == name).map(|index| index as InodeId + 1).ok_or(ENOENT)
    }

    fn stat(&self, inode: InodeId) -> Result<Stat, Errno> {
        if inode == 0 {
            return Ok(Stat { kind: Kind::Dir, size: self.entries.len() as u64 });
        }
        Ok(Stat { kind: Kind::File, size: self.file(inode)?.data.len() as u64 })
    }

    fn read(&self, inode: InodeId, offset: u64, buffer: &mut [u8]) -> Result<usize, Errno> {
        let data = self.file(inode)?.data;
        let offset = (offset as usize).min(data.len());
        let count = buffer.len().min(data.len() - offset);
        buffer[..count].copy_from_slice(&data[offset..offset + count]);
        Ok(count)
    }

    fn readdir(&self, dir: InodeId, index: usize) -> Result<Option<String>, Errno> {
        if dir != 0 {
            return Err(ENOTDIR);
        }
        Ok(self.entries.get(index).map(|entry| entry.name.clone()))
    }
}
