use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::sync::SpinLock;
use crate::syscall::{EEXIST, EINVAL, EISDIR, ENOENT, ENOSPC, ENOTDIR, ENOTEMPTY};
use crate::time;
use crate::vfs::{Errno, Filesystem, InodeId, Kind, Stat};

const MAX_FILE_SIZE: u64 = 16 * 1024 * 1024;

enum Node {
    File(Vec<u8>),
    Dir(Vec<(String, InodeId)>),
}

struct Inner {
    nodes: Vec<Option<Node>>,
    /// `nodes` ile aynı indeksli değişiklik zamanları (Unix saniyesi).
    mtimes: Vec<u64>,
}

/// Bellekte duran, yazılabilir basit dosya sistemi. i-node numarası düğüm dizisindeki indekstir.
pub struct RamFs {
    inner: SpinLock<Inner>,
}

impl RamFs {
    pub fn new() -> Self {
        Self {
            inner: SpinLock::new(Inner {
                nodes: alloc::vec![Some(Node::Dir(Vec::new()))],
                mtimes: alloc::vec![time::now()],
            }),
        }
    }
}

impl Inner {
    fn node(&self, inode: InodeId) -> Result<&Node, Errno> {
        self.nodes.get(inode as usize).and_then(Option::as_ref).ok_or(ENOENT)
    }

    fn node_mut(&mut self, inode: InodeId) -> Result<&mut Node, Errno> {
        self.nodes.get_mut(inode as usize).and_then(Option::as_mut).ok_or(ENOENT)
    }

    fn touch(&mut self, inode: InodeId) {
        if let Some(slot) = self.mtimes.get_mut(inode as usize) {
            *slot = time::now();
        }
    }

    fn find(&self, dir: InodeId, name: &str) -> Result<Option<InodeId>, Errno> {
        match self.node(dir)? {
            Node::Dir(entries) => Ok(entries.iter().find(|(entry, _)| entry == name).map(|(_, inode)| *inode)),
            Node::File(_) => Err(ENOTDIR),
        }
    }

    fn remove_entry(&mut self, dir: InodeId, name: &str) {
        if let Some(Some(Node::Dir(entries))) = self.nodes.get_mut(dir as usize) {
            entries.retain(|(entry, _)| entry != name);
        }
    }

    /// `ancestor`'ın altında (kendisi dahil) `inode` var mı? Dizini kendi altına taşımayı engellemek için.
    fn contains(&self, ancestor: InodeId, inode: InodeId) -> bool {
        if ancestor == inode {
            return true;
        }
        match self.node(ancestor) {
            Ok(Node::Dir(entries)) => entries.iter().any(|(_, child)| self.contains(*child, inode)),
            _ => false,
        }
    }
}

impl Filesystem for RamFs {
    fn fs_type(&self) -> &'static str {
        "tmpfs"
    }

    fn root(&self) -> InodeId {
        0
    }

    fn lookup(&self, dir: InodeId, name: &str) -> Result<InodeId, Errno> {
        self.inner.lock().find(dir, name)?.ok_or(ENOENT)
    }

    fn stat(&self, inode: InodeId) -> Result<Stat, Errno> {
        let inner = self.inner.lock();
        let mtime = inner.mtimes.get(inode as usize).copied().unwrap_or(0);
        Ok(match inner.node(inode)? {
            Node::File(data) => Stat { kind: Kind::File, size: data.len() as u64, mtime, ino: 0, dev: 0 },
            Node::Dir(entries) => Stat { kind: Kind::Dir, size: entries.len() as u64, mtime, ino: 0, dev: 0 },
        })
    }

    fn read(&self, inode: InodeId, offset: u64, buffer: &mut [u8]) -> Result<usize, Errno> {
        let inner = self.inner.lock();
        match inner.node(inode)? {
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
        let inner = self.inner.lock();
        match inner.node(dir)? {
            Node::Dir(entries) => Ok(entries.get(index).map(|(name, _)| name.clone())),
            Node::File(_) => Err(ENOTDIR),
        }
    }

    fn write(&self, inode: InodeId, offset: u64, buffer: &[u8]) -> Result<usize, Errno> {
        let end = offset.checked_add(buffer.len() as u64).ok_or(EINVAL)?;
        if end > MAX_FILE_SIZE {
            return Err(ENOSPC);
        }
        let mut inner = self.inner.lock();
        match inner.node_mut(inode)? {
            Node::File(data) => {
                if data.len() < end as usize {
                    data.resize(end as usize, 0);
                }
                data[offset as usize..end as usize].copy_from_slice(buffer);
            }
            Node::Dir(_) => return Err(EISDIR),
        }
        inner.touch(inode);
        Ok(buffer.len())
    }

    fn create(&self, dir: InodeId, name: &str, kind: Kind) -> Result<InodeId, Errno> {
        if name.is_empty() || name.contains('/') {
            return Err(EINVAL);
        }
        let mut inner = self.inner.lock();
        if inner.find(dir, name)?.is_some() {
            return Err(EEXIST);
        }
        let inode = inner.nodes.len() as InodeId;
        inner.nodes.push(Some(match kind {
            Kind::File => Node::File(Vec::new()),
            Kind::Dir => Node::Dir(Vec::new()),
            Kind::Char | Kind::Fifo | Kind::Symlink => return Err(EINVAL),
        }));
        inner.mtimes.push(time::now());
        if let Some(Some(Node::Dir(entries))) = inner.nodes.get_mut(dir as usize) {
            entries.push((name.to_string(), inode));
        }
        inner.touch(dir);
        Ok(inode)
    }

    fn unlink(&self, dir: InodeId, name: &str) -> Result<(), Errno> {
        let mut inner = self.inner.lock();
        let target = inner.find(dir, name)?.ok_or(ENOENT)?;
        if let Node::Dir(children) = inner.node(target)? {
            if !children.is_empty() {
                return Err(ENOTEMPTY);
            }
        }
        inner.nodes[target as usize] = None;
        inner.remove_entry(dir, name);
        inner.touch(dir);
        Ok(())
    }

    fn truncate(&self, inode: InodeId) -> Result<(), Errno> {
        self.set_size(inode, 0)
    }

    fn set_size(&self, inode: InodeId, size: u64) -> Result<(), Errno> {
        if size > MAX_FILE_SIZE {
            return Err(ENOSPC);
        }
        let mut inner = self.inner.lock();
        match inner.node_mut(inode)? {
            Node::File(data) => data.resize(size as usize, 0),
            Node::Dir(_) => return Err(EISDIR),
        }
        inner.touch(inode);
        Ok(())
    }

    fn set_mtime(&self, inode: InodeId, seconds: u64) -> Result<(), Errno> {
        let mut inner = self.inner.lock();
        inner.node(inode)?;
        inner.mtimes[inode as usize] = seconds;
        Ok(())
    }

    fn rename(&self, old_dir: InodeId, old_name: &str, new_dir: InodeId, new_name: &str) -> Result<(), Errno> {
        if new_name.is_empty() || new_name.contains('/') || new_name == "." || new_name == ".." {
            return Err(EINVAL);
        }
        let mut inner = self.inner.lock();
        let moving = inner.find(old_dir, old_name)?.ok_or(ENOENT)?;
        if inner.node(new_dir).is_err() || !matches!(inner.node(new_dir)?, Node::Dir(_)) {
            return Err(ENOTDIR);
        }
        let moving_is_dir = matches!(inner.node(moving)?, Node::Dir(_));
        if moving_is_dir && inner.contains(moving, new_dir) {
            return Err(EINVAL); // dizini kendi altına taşıma
        }
        if let Some(existing) = inner.find(new_dir, new_name)? {
            if existing == moving {
                return Ok(()); // aynı düğüm (aynı ad ya da aynı yer)
            }
            match inner.node(existing)? {
                Node::Dir(children) => {
                    if !moving_is_dir {
                        return Err(EISDIR);
                    }
                    if !children.is_empty() {
                        return Err(ENOTEMPTY);
                    }
                }
                Node::File(_) => {
                    if moving_is_dir {
                        return Err(ENOTDIR);
                    }
                }
            }
            inner.nodes[existing as usize] = None;
            inner.remove_entry(new_dir, new_name);
        }
        inner.remove_entry(old_dir, old_name);
        if let Some(Some(Node::Dir(entries))) = inner.nodes.get_mut(new_dir as usize) {
            entries.push((new_name.to_string(), moving));
        }
        inner.touch(old_dir);
        inner.touch(new_dir);
        Ok(())
    }
}
