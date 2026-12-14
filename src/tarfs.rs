use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::initrd::{self, TarEntry};
use crate::syscall::{EISDIR, ENOENT, ENOTDIR};
use crate::vfs::{Errno, Filesystem, InodeId, Kind, Stat};

struct Node {
    name: String,
    kind: Kind,
    data: &'static [u8],
    children: Vec<usize>,
}

/// initrd.tar'ın salt okunur, hiyerarşik görünümü. i-node numarası düğüm dizisindeki indekstir (0 = kök).
/// Tar'da açıkça dizin girişi olmasa bile, yollardaki ara dizinler kendiliğinden oluşturulur.
pub struct TarFs {
    nodes: Vec<Node>,
}

impl TarFs {
    pub fn from_initrd() -> Self {
        Self::from_entries(initrd::entries())
    }

    fn from_entries(entries: Vec<TarEntry>) -> Self {
        let mut fs = Self {
            nodes: alloc::vec![Node {
                name: String::new(),
                kind: Kind::Dir,
                data: &[],
                children: Vec::new(),
            }],
        };
        for entry in entries {
            let components: Vec<&str> = entry.name.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
            let Some((last, parents)) = components.split_last() else {
                continue;
            };
            let mut current = 0;
            for part in parents {
                current = fs.child_or_insert(current, part, Kind::Dir, &[]);
            }
            fs.child_or_insert(current, last, if entry.is_dir { Kind::Dir } else { Kind::File }, entry.data);
        }
        fs
    }

    fn child_or_insert(&mut self, parent: usize, name: &str, kind: Kind, data: &'static [u8]) -> usize {
        if let Some(&child) = self.nodes[parent].children.iter().find(|&&child| self.nodes[child].name == name) {
            if kind == Kind::File {
                self.nodes[child].data = data;
            }
            return child;
        }
        let index = self.nodes.len();
        self.nodes.push(Node {
            name: name.to_string(),
            kind,
            data,
            children: Vec::new(),
        });
        self.nodes[parent].children.push(index);
        index
    }

    fn node(&self, inode: InodeId) -> Result<&Node, Errno> {
        self.nodes.get(inode as usize).ok_or(ENOENT)
    }
}

impl Filesystem for TarFs {
    fn fs_type(&self) -> &'static str {
        "rootfs"
    }

    fn root(&self) -> InodeId {
        0
    }

    fn lookup(&self, dir: InodeId, name: &str) -> Result<InodeId, Errno> {
        let node = self.node(dir)?;
        if node.kind != Kind::Dir {
            return Err(ENOTDIR);
        }
        node.children.iter().find(|&&child| self.nodes[child].name == name).map(|&child| child as InodeId).ok_or(ENOENT)
    }

    fn stat(&self, inode: InodeId) -> Result<Stat, Errno> {
        let node = self.node(inode)?;
        Ok(match node.kind {
            Kind::Dir => Stat { kind: Kind::Dir, size: node.children.len() as u64, mtime: 0, ino: 0, dev: 0 },
            _ => Stat { kind: Kind::File, size: node.data.len() as u64, mtime: 0, ino: 0, dev: 0 },
        })
    }

    fn read(&self, inode: InodeId, offset: u64, buffer: &mut [u8]) -> Result<usize, Errno> {
        let node = self.node(inode)?;
        if node.kind == Kind::Dir {
            return Err(EISDIR);
        }
        let offset = (offset as usize).min(node.data.len());
        let count = buffer.len().min(node.data.len() - offset);
        buffer[..count].copy_from_slice(&node.data[offset..offset + count]);
        Ok(count)
    }

    fn readdir(&self, dir: InodeId, index: usize) -> Result<Option<String>, Errno> {
        let node = self.node(dir)?;
        if node.kind != Kind::Dir {
            return Err(ENOTDIR);
        }
        Ok(node.children.get(index).map(|&child| self.nodes[child].name.clone()))
    }
}
