use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::sync::SpinLock;
use crate::syscall::{EEXIST, EINVAL, EISDIR, ENOENT, ENOSPC, ENOTDIR, ENOTEMPTY};
use crate::vfs::{Errno, Filesystem, InodeId, Kind, Stat};

const MAX_FILE_SIZE: u64 = 16 * 1024 * 1024;

enum Node {
    File(Vec<u8>),
    Dir(Vec<(String, InodeId)>),
}

/// Bellekte duran, yazılabilir basit dosya sistemi. i-node numarası düğüm dizisindeki indekstir.
pub struct RamFs {
    nodes: SpinLock<Vec<Option<Node>>>,
}

impl RamFs {
    pub fn new() -> Self {
        Self {
            nodes: SpinLock::new(alloc::vec![Some(Node::Dir(Vec::new()))]),
        }
    }
}

fn node(nodes: &[Option<Node>], inode: InodeId) -> Result<&Node, Errno> {
    nodes.get(inode as usize).and_then(Option::as_ref).ok_or(ENOENT)
}

impl Filesystem for RamFs {
    fn root(&self) -> InodeId {
        0
    }

    fn lookup(&self, dir: InodeId, name: &str) -> Result<InodeId, Errno> {
        let nodes = self.nodes.lock();
        match node(&nodes, dir)? {
            Node::Dir(entries) => entries.iter().find(|(entry, _)| entry == name).map(|(_, inode)| *inode).ok_or(ENOENT),
            Node::File(_) => Err(ENOTDIR),
        }
    }

    fn stat(&self, inode: InodeId) -> Result<Stat, Errno> {
        let nodes = self.nodes.lock();
        Ok(match node(&nodes, inode)? {
            Node::File(data) => Stat { kind: Kind::File, size: data.len() as u64 },
            Node::Dir(entries) => Stat { kind: Kind::Dir, size: entries.len() as u64 },
        })
    }

    fn read(&self, inode: InodeId, offset: u64, buffer: &mut [u8]) -> Result<usize, Errno> {
        let nodes = self.nodes.lock();
        match node(&nodes, inode)? {
            Node::File(data) => {
                let offset = (offset as usize).min(data.len());
                let count = buffer.len().min(data.len() - offset);
                buffer[..count].copy_from_slice(&data[offset..offset + count]);
                Ok(count)
            }
            Node::Dir(_) => Err(EISDIR),
        }
    }

    fn readdir(&self, dir: InodeId, index: usize) -> Result<Option<String>, Errno> {
        let nodes = self.nodes.lock();
        match node(&nodes, dir)? {
            Node::Dir(entries) => Ok(entries.get(index).map(|(name, _)| name.clone())),
            Node::File(_) => Err(ENOTDIR),
        }
    }

    fn write(&self, inode: InodeId, offset: u64, buffer: &[u8]) -> Result<usize, Errno> {
        let end = offset.checked_add(buffer.len() as u64).ok_or(EINVAL)?;
        if end > MAX_FILE_SIZE {
            return Err(ENOSPC);
        }
        let mut nodes = self.nodes.lock();
        match nodes.get_mut(inode as usize).and_then(Option::as_mut).ok_or(ENOENT)? {
            Node::File(data) => {
                if data.len() < end as usize {
                    data.resize(end as usize, 0);
                }
                data[offset as usize..end as usize].copy_from_slice(buffer);
                Ok(buffer.len())
            }
            Node::Dir(_) => Err(EISDIR),
        }
    }

    fn create(&self, dir: InodeId, name: &str, kind: Kind) -> Result<InodeId, Errno> {
        if name.is_empty() || name.contains('/') {
            return Err(EINVAL);
        }
        let mut nodes = self.nodes.lock();
        match node(&nodes, dir)? {
            Node::Dir(entries) => {
                if entries.iter().any(|(entry, _)| entry == name) {
                    return Err(EEXIST);
                }
            }
            Node::File(_) => return Err(ENOTDIR),
        }
        let inode = nodes.len() as InodeId;
        nodes.push(Some(match kind {
            Kind::File => Node::File(Vec::new()),
            Kind::Dir => Node::Dir(Vec::new()),
            Kind::Char | Kind::Fifo => return Err(EINVAL),
        }));
        if let Some(Some(Node::Dir(entries))) = nodes.get_mut(dir as usize) {
            entries.push((name.to_string(), inode));
        }
        Ok(inode)
    }

    fn unlink(&self, dir: InodeId, name: &str) -> Result<(), Errno> {
        let mut nodes = self.nodes.lock();
        let target = match node(&nodes, dir)? {
            Node::Dir(entries) => entries.iter().find(|(entry, _)| entry == name).map(|(_, inode)| *inode).ok_or(ENOENT)?,
            Node::File(_) => return Err(ENOTDIR),
        };
        if let Node::Dir(children) = node(&nodes, target)? {
            if !children.is_empty() {
                return Err(ENOTEMPTY);
            }
        }
        nodes[target as usize] = None;
        if let Some(Some(Node::Dir(entries))) = nodes.get_mut(dir as usize) {
            entries.retain(|(entry, _)| entry != name);
        }
        Ok(())
    }

    fn truncate(&self, inode: InodeId) -> Result<(), Errno> {
        let mut nodes = self.nodes.lock();
        match nodes.get_mut(inode as usize).and_then(Option::as_mut).ok_or(ENOENT)? {
            Node::File(data) => {
                data.clear();
                Ok(())
            }
            Node::Dir(_) => Err(EISDIR),
        }
    }
}
