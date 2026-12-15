use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::blockdev;
use crate::devfs::DevFs;
use crate::ext2::Ext2;
use crate::files::Handle;
use crate::println;
use crate::ramfs::RamFs;
use crate::sync::SpinLock;
use crate::syscall::{EBUSY, EEXIST, EINVAL, EISDIR, ENAMETOOLONG, ENOENT, ENOTDIR, EROFS, EXDEV};
use crate::tarfs::TarFs;

pub type Errno = i64;
pub type InodeId = u64;

const MAX_PATH_COMPONENT: usize = 255;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Dir,
    /// Konsol gibi karakter aygıtı (yalnızca `fstat` sonucunda görünür).
    Char,
    /// Boru (yalnızca `fstat` sonucunda görünür).
    Fifo,
    /// Sembolik bağ.
    Symlink,
}

#[derive(Clone, Copy, Debug)]
pub struct Stat {
    pub kind: Kind,
    pub size: u64,
    /// Son değişiklik zamanı (Unix saniyesi); zaman damgası tutmayan dosya sistemlerinde 0.
    pub mtime: u64,
    /// i-node numarası ve dosya sistemi kimliği (`st_ino`, `st_dev`): dosya sistemleri 0 bırakır, `Resolved::stat` doldurur.
    pub ino: u64,
    pub dev: u64,
}

/// Her dosya sistemi türünün uygulaması gereken arayüz. İşlemler `i-node` numaralarıyla yapılır;
/// yol çözümleme ve bağlama noktaları bu katmanın dışında (`resolve`) yürür.
pub trait Filesystem: Send + Sync {
    fn fs_type(&self) -> &'static str {
        "unknown"
    }
    /// Bekleyen (önbellekteki) yazmaları kalıcı depolamaya iter. Yazma önbelleği olmayan dosya sistemlerinde yapacak bir şey yoktur.
    fn sync(&self) -> Result<(), Errno> {
        Ok(())
    }
    fn root(&self) -> InodeId;
    /// Özel aygıtlar ve dinamik tanıtıcılar için açılış başına Handle üretir.
    fn open_handle(&self, _inode: InodeId, _flags: u64) -> Result<Option<Arc<dyn Handle>>, Errno> {
        Ok(None)
    }
    fn lookup(&self, dir: InodeId, name: &str) -> Result<InodeId, Errno>;
    fn stat(&self, inode: InodeId) -> Result<Stat, Errno>;
    fn read(&self, inode: InodeId, offset: u64, buffer: &mut [u8]) -> Result<usize, Errno>;
    fn readdir(&self, dir: InodeId, index: usize) -> Result<Option<String>, Errno>;
    fn readlink(&self, _inode: InodeId) -> Result<String, Errno> {
        Err(EINVAL)
    }

    fn write(&self, _inode: InodeId, _offset: u64, _buffer: &[u8]) -> Result<usize, Errno> {
        Err(EROFS)
    }
    fn create(&self, _dir: InodeId, _name: &str, _kind: Kind) -> Result<InodeId, Errno> {
        Err(EROFS)
    }
    fn unlink(&self, _dir: InodeId, _name: &str) -> Result<(), Errno> {
        Err(EROFS)
    }
    fn truncate(&self, _inode: InodeId) -> Result<(), Errno> {
        Err(EROFS)
    }
    /// `ftruncate`: dosyayı `size` bayta kısaltır ya da (boşluklu) uzatır.
    fn set_size(&self, _inode: InodeId, _size: u64) -> Result<(), Errno> {
        Err(EROFS)
    }
    /// `utimensat`: değişiklik zamanını ayarlar.
    fn set_mtime(&self, _inode: InodeId, _seconds: u64) -> Result<(), Errno> {
        Err(EROFS)
    }
    /// Aynı dosya sistemi içinde yeniden adlandırma/taşıma; hedef varsa (uyumlu türdeyse) değiştirilir.
    fn rename(
        &self,
        _old_dir: InodeId,
        _old_name: &str,
        _new_dir: InodeId,
        _new_name: &str,
    ) -> Result<(), Errno> {
        Err(EROFS)
    }
}

struct Mount {
    components: Vec<String>,
    path: String,
    fs_type: &'static str,
    fs: Arc<dyn Filesystem>,
}

static MOUNTS: SpinLock<Vec<Mount>> = SpinLock::new(Vec::new());

/// Kök (`/`) initrd'nin salt okunur, hiyerarşik görünümüdür (`/bin`, `/usr`...); `/tmp` RAM üzerinde
/// yazılabilir bir dosya sistemidir.
pub fn init() {
    mount("/", Arc::new(TarFs::from_initrd()));
    mount("/tmp", Arc::new(RamFs::new()));
    mount("/dev", Arc::new(DevFs));
    if blockdev::capacity_sectors().is_some() {
        match Ext2::mount() {
            Ok(fs) => mount("/data", Arc::new(fs)),
            Err(errno) => println!("disk bagli degil: ext2 baglanamadi (hata {})", errno),
        }
    }
}

/// Bağlı tüm dosya sistemlerini `sync` eder (`sync` sistem çağrısı, kapanış, arka plan boşaltıcısı). İlk hatayı döndürür.
pub fn sync_all() -> Result<(), Errno> {
    let filesystems: Vec<Arc<dyn Filesystem>> =
        MOUNTS.lock().iter().map(|mount| mount.fs.clone()).collect();
    let mut result = Ok(());
    for fs in filesystems {
        if let Err(error) = fs.sync() {
            result = result.and(Err(error));
        }
    }
    result
}

/// Arka plan boşaltıcısı: en eski kirli veri `ext2::DIRTY_EXPIRE` vuruştan (10 sn) uzun beklediyse her şeyi diske yazar.
fn flusher() {
    loop {
        crate::scheduler::sleep(100);
        if crate::ext2::dirty_expired(crate::pit::ticks()) {
            let _ = sync_all();
        }
    }
}

pub fn start_flusher() {
    crate::scheduler::spawn(flusher);
}

pub fn mount(path: &str, fs: Arc<dyn Filesystem>) {
    let components = normalize(path).expect("gecersiz baglama yolu");
    let path = if components.is_empty() {
        String::from("/")
    } else {
        let mut canonical = String::new();
        for component in &components {
            canonical.push('/');
            canonical.push_str(component);
        }
        canonical
    };
    let fs_type = fs.fs_type();
    let mut mounts = MOUNTS.lock();
    mounts.retain(|mount| mount.components != components);
    mounts.push(Mount { components, path, fs_type, fs });
}

pub fn mount_list() -> Vec<(String, &'static str)> {
    MOUNTS.lock().iter().map(|mount| (mount.path.clone(), mount.fs_type)).collect()
}

/// "." ve ".." bileşenlerini ve çift eğik çizgileri sözcüksel olarak temizler.
/// Yalnızca mutlak yollar kabul edilir.
fn normalize(path: &str) -> Result<Vec<String>, Errno> {
    if !path.starts_with('/') {
        return Err(EINVAL);
    }
    let mut components: Vec<String> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                components.pop();
            }
            name => {
                if name.len() > MAX_PATH_COMPONENT {
                    return Err(ENAMETOOLONG);
                }
                components.push(name.to_string());
            }
        }
    }
    Ok(components)
}

/// Mutlak yolu temizlenmiş, tek eğik çizgili kanonik biçime getirir (`/a/../b//c` → `/b/c`).
pub fn canonical(path: &str) -> Result<String, Errno> {
    let components = normalize(path)?;
    if components.is_empty() {
        return Ok(String::from("/"));
    }
    let mut result = String::new();
    for component in components {
        result.push('/');
        result.push_str(&component);
    }
    Ok(result)
}

/// En uzun eşleşen bağlama noktasını bulur ve kalan bileşenlerle birlikte döndürür.
fn find_mount(components: &[String]) -> (Arc<dyn Filesystem>, usize) {
    let mounts = MOUNTS.lock();
    let mut best: Option<(&Mount, usize)> = None;
    for mount in mounts.iter() {
        let length = mount.components.len();
        if length <= components.len()
            && components[..length] == mount.components[..]
            && best.is_none_or(|(_, best_length)| length >= best_length)
        {
            best = Some((mount, length));
        }
    }
    let (mount, length) = best.expect("kok dosya sistemi bagli degil");
    (mount.fs.clone(), length)
}

#[derive(Clone)]
pub struct Resolved {
    pub fs: Arc<dyn Filesystem>,
    pub inode: InodeId,
}

impl Resolved {
    /// Dosya sistemi `stat`'ı artı i-node numarası ve dosya sistemi kimliği (aynı dosya aynı `(dev, ino)` verir).
    pub fn stat(&self) -> Result<Stat, Errno> {
        let mut stat = self.fs.stat(self.inode)?;
        stat.ino = self.inode;
        stat.dev = Arc::as_ptr(&self.fs) as *const () as u64;
        Ok(stat)
    }
}

pub fn resolve(path: &str) -> Result<Resolved, Errno> {
    let mut components = normalize(path)?;
    follow_proc_self(&mut components);
    walk(&components)
}

fn follow_proc_self(components: &mut Vec<String>) {
    if components.len() >= 2 && components[0] == "proc" && components[1] == "self" {
        components[1] = crate::scheduler::current_pid().to_string();
    }
}

pub fn readlink(path: &str) -> Result<String, Errno> {
    let components = normalize(path)?;
    let (parent, name) = {
        let mut parent_components = components.clone();
        let name = parent_components.pop().ok_or(EINVAL)?;
        (walk(&parent_components)?, name)
    };
    let inode = parent.fs.lookup(parent.inode, &name)?;
    parent.fs.readlink(inode)
}

pub fn lstat(path: &str) -> Result<Stat, Errno> {
    let components = normalize(path)?;
    walk(&components)?.stat()
}

fn walk(components: &[String]) -> Result<Resolved, Errno> {
    let (fs, skip) = find_mount(components);
    let mut inode = fs.root();
    for name in &components[skip..] {
        if fs.stat(inode)?.kind != Kind::Dir {
            return Err(ENOTDIR);
        }
        inode = fs.lookup(inode, name)?;
    }
    Ok(Resolved { fs, inode })
}

/// Yolun son bileşeninin ebeveyn dizinini çözer ve (ebeveyn, son isim) döndürür.
fn resolve_parent(path: &str) -> Result<(Resolved, String), Errno> {
    let mut components = normalize(path)?;
    let name = components.pop().ok_or(EINVAL)?;
    let parent = walk(&components)?;
    if parent.fs.stat(parent.inode)?.kind != Kind::Dir {
        return Err(ENOTDIR);
    }
    Ok((parent, name))
}

pub struct OpenOptions {
    pub create: bool,
    pub truncate: bool,
    pub write: bool,
}

/// Dosyayı açar (gerekirse oluşturur). Dizin açılabilir ama yazma için açılamaz.
pub fn open(path: &str, options: &OpenOptions) -> Result<Resolved, Errno> {
    let resolved = match resolve(path) {
        Ok(resolved) => resolved,
        Err(ENOENT) if options.create => {
            let (parent, name) = resolve_parent(path)?;
            let inode = parent.fs.create(parent.inode, &name, Kind::File)?;
            return Ok(Resolved {
                fs: parent.fs,
                inode,
            });
        }
        Err(error) => return Err(error),
    };
    let stat = resolved.fs.stat(resolved.inode)?;
    if stat.kind == Kind::Dir && options.write {
        return Err(EISDIR);
    }
    if options.truncate && options.write && stat.kind == Kind::File {
        resolved.fs.truncate(resolved.inode)?;
    }
    Ok(resolved)
}

pub fn mkdir(path: &str) -> Result<(), Errno> {
    if resolve(path).is_ok() {
        return Err(EEXIST);
    }
    let (parent, name) = resolve_parent(path)?;
    parent.fs.create(parent.inode, &name, Kind::Dir)?;
    Ok(())
}

pub fn unlink(path: &str) -> Result<(), Errno> {
    let (parent, name) = resolve_parent(path)?;
    parent.fs.unlink(parent.inode, &name)
}

/// Yeniden adlandırır/taşır. İki yol aynı dosya sisteminde olmalı (`EXDEV`); bağlama noktası taşınamaz (`EBUSY`).
pub fn rename(old: &str, new: &str) -> Result<(), Errno> {
    let (old_parent, old_name) = resolve_parent(old)?;
    let (new_parent, new_name) = resolve_parent(new)?;
    if !Arc::ptr_eq(&old_parent.fs, &new_parent.fs) {
        return Err(EXDEV);
    }
    let existing = resolve(old)?;
    if !Arc::ptr_eq(&existing.fs, &old_parent.fs) || existing.inode == old_parent.fs.root() {
        return Err(EBUSY); // bağlama noktası ya da kök
    }
    old_parent
        .fs
        .rename(old_parent.inode, &old_name, new_parent.inode, &new_name)
}

/// Yoldaki dosyanın boyutunu ayarlar (`truncate`).
pub fn set_size(path: &str, size: u64) -> Result<(), Errno> {
    let resolved = resolve(path)?;
    resolved.fs.set_size(resolved.inode, size)
}

/// Yoldaki dosyanın değişiklik zamanını ayarlar (`utimensat`).
pub fn set_mtime(path: &str, seconds: u64) -> Result<(), Errno> {
    let resolved = resolve(path)?;
    resolved.fs.set_mtime(resolved.inode, seconds)
}

pub fn stat(path: &str) -> Result<Stat, Errno> {
    resolve(path)?.stat()
}

/// Dosyanın tamamını okur (program yüklemek için).
pub fn read_file(path: &str) -> Result<Vec<u8>, Errno> {
    let resolved = resolve(path)?;
    let stat = resolved.fs.stat(resolved.inode)?;
    if stat.kind != Kind::File {
        return Err(EISDIR);
    }
    let mut data = alloc::vec![0u8; stat.size as usize];
    let mut filled = 0;
    while filled < data.len() {
        let count = resolved
            .fs
            .read(resolved.inode, filled as u64, &mut data[filled..])?;
        if count == 0 {
            break;
        }
        filled += count;
    }
    data.truncate(filled);
    Ok(data)
}
