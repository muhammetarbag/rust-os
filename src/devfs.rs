use alloc::string::{String, ToString};

use crate::syscall::{EISDIR, ENOENT, ENOTDIR};
use crate::vfs::{Errno, Filesystem, InodeId, Kind, Stat};

const ROOT: InodeId = 0;
const NULL: InodeId = 1;
const ZERO: InodeId = 2;
const DEVICES: [(&str, InodeId); 2] = [("null", NULL), ("zero", ZERO)];

/// `/dev`: `null` (okuma hemen dosya sonu, yazma her şeyi yutar) ve `zero` (okuma sıfır baytlar verir).
pub struct DevFs;

impl Filesystem for DevFs {
    fn root(&self) -> InodeId {
        ROOT
    }

    fn lookup(&self, dir: InodeId, name: &str) -> Result<InodeId, Errno> {
        if dir != ROOT {
            return Err(ENOTDIR);
        }
        DEVICES.iter().find(|(device, _)| *device == name).map(|&(_, inode)| inode).ok_or(ENOENT)
    }

    fn stat(&self, inode: InodeId) -> Result<Stat, Errno> {
        match inode {
            ROOT => Ok(Stat { kind: Kind::Dir, size: DEVICES.len() as u64, mtime: 0, ino: 0, dev: 0 }),
            NULL | ZERO => Ok(Stat { kind: Kind::Char, size: 0, mtime: 0, ino: 0, dev: 0 }),
            _ => Err(ENOENT),
        }
    }

    fn read(&self, inode: InodeId, _offset: u64, buffer: &mut [u8]) -> Result<usize, Errno> {
        match inode {
            NULL => Ok(0),
            ZERO => {
                buffer.fill(0);
                Ok(buffer.len())
            }
            ROOT => Err(EISDIR),
            _ => Err(ENOENT),
        }
    }

    fn write(&self, inode: InodeId, _offset: u64, buffer: &[u8]) -> Result<usize, Errno> {
        match inode {
            NULL | ZERO => Ok(buffer.len()),
            ROOT => Err(EISDIR),
            _ => Err(ENOENT),
        }
    }

    fn readdir(&self, dir: InodeId, index: usize) -> Result<Option<String>, Errno> {
        if dir != ROOT {
            return Err(ENOTDIR);
        }
        Ok(DEVICES.get(index).map(|(name, _)| name.to_string()))
    }
}
