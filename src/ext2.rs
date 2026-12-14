//! ext2 dosya sistemi (sade alt küme): 1-4 KiB bloklar, 128+ bayt i-node, doğrudan + tek + çift dolaylı bloklar,
//! doğrusal dizinler. Her değişiklik anında diske yazılır (önbellek yok), süperblok ve grup tanımlayıcılarındaki
//! boş sayaçları güncel tutulur ki `e2fsck` tutarlı bulsun. Bilinmeyen özellikli imajlar bağlanmaz.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::blockdev::{self, BlockError, SECTOR_SIZE};
use crate::sync::Mutex;
use crate::syscall::{EEXIST, EFBIG, EINVAL, EIO, EISDIR, ENAMETOOLONG, ENOENT, ENOSPC, ENOTDIR, ENOTEMPTY};
use crate::time;
use crate::vfs::{Errno, Filesystem, InodeId, Kind, Stat};

const MAGIC: u16 = 0xEF53;
const ROOT_INODE: u32 = 2;
const SUPERBLOCK_OFFSET: usize = 1024;
const INODE_RAW_SIZE: usize = 128;
const INCOMPAT_FILETYPE: u32 = 0x2;
const RO_COMPAT_SPARSE_SUPER: u32 = 0x1;
const RO_COMPAT_LARGE_FILE: u32 = 0x2;
const S_IFMT: u16 = 0o170_000;
const S_IFDIR: u16 = 0o040_000;
const S_IFREG: u16 = 0o100_000;
const DIRECT_BLOCKS: u32 = 12;
const INDIRECT_SLOT: usize = 12;
const DOUBLE_INDIRECT_SLOT: usize = 13;
const TRIPLE_INDIRECT_SLOT: usize = 14;
const MAX_NAME: usize = 255;
const GROUP_DESCRIPTOR_SIZE: usize = 32;
/// Blok önbelleğinin en büyük boyutu (bayt).
const CACHE_BYTES: usize = 1024 * 1024;

// Blok önbelleği denetimi ve sayaçları (`diskstat` aracı için). Önbellek GERİ YAZMALIDIR (write-back): yazmalar yalnızca
// önbellekte "kirli" işaretlenir; diske `sync` (fsync/sync sistem çağrıları, kapanış, `DIRTY_EXPIRE` sonra arka plan boşaltıcısı)
// ya da önbellekten atılma sırasında gider. Kirli bloklar blok numarasına göre sıralı ve bitişik olanlar birleştirilerek yazılır.
// `diskstat wthrough` ile yazma-geçişli kipe dönülür (her yazma hemen diske).
static CACHE_ENABLED: AtomicBool = AtomicBool::new(true);
static WRITE_BACK: AtomicBool = AtomicBool::new(true);
/// Kirli (henüz diske yazılmamış) blok sayısı ve ilk kirlenme anı (vuruş; 0 = temiz).
static DIRTY_BLOCKS: AtomicU64 = AtomicU64::new(0);
static DIRTY_SINCE: AtomicU64 = AtomicU64::new(0);
/// Arka plan boşaltıcısı: ilk kirlenmeden bu kadar vuruş sonra (10 sn) her şey diske yazılır.
pub const DIRTY_EXPIRE: u64 = 1000;

pub fn set_write_back(enabled: bool) {
    WRITE_BACK.store(enabled, Ordering::Relaxed);
}

pub fn dirty_blocks() -> u64 {
    DIRTY_BLOCKS.load(Ordering::Relaxed)
}

/// Verilen vuruşta en eski kirli veri `DIRTY_EXPIRE` kadar beklediyse `true`.
pub fn dirty_expired(now: u64) -> bool {
    let since = DIRTY_SINCE.load(Ordering::Relaxed);
    since != 0 && now.wrapping_sub(since) >= DIRTY_EXPIRE
}
static CACHE_CLEAR: AtomicBool = AtomicBool::new(false);
static CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static CACHE_MISSES: AtomicU64 = AtomicU64::new(0);

/// Önbelleği açar/kapatır (kapalıyken her okuma diske gider; ölçüm için taban çizgisi).
pub fn set_cache_enabled(enabled: bool) {
    CACHE_ENABLED.store(enabled, Ordering::Relaxed);
}

/// Önbellek içeriğini bir sonraki erişimde boşaltır (soğuk başlangıç ölçümü için).
pub fn clear_cache() {
    CACHE_CLEAR.store(true, Ordering::Relaxed);
}

pub fn reset_cache_stats() {
    CACHE_HITS.store(0, Ordering::Relaxed);
    CACHE_MISSES.store(0, Ordering::Relaxed);
}

/// (isabet, ıskalama)
pub fn cache_stats() -> (u64, u64) {
    (CACHE_HITS.load(Ordering::Relaxed), CACHE_MISSES.load(Ordering::Relaxed))
}

struct CachedBlock {
    data: Vec<u8>,
    /// Son kullanım sırası (en küçük olan en eski; dolunca o atılır).
    stamp: u64,
    /// Önbellekteki kopya diskteninden yeni (henüz yazılmadı).
    dirty: bool,
}

struct BlockCache {
    entries: BTreeMap<u32, CachedBlock>,
    clock: u64,
}

impl BlockCache {
    fn new() -> Self {
        Self { entries: BTreeMap::new(), clock: 0 }
    }

    fn get(&mut self, block: u32) -> Option<&[u8]> {
        self.clock += 1;
        let clock = self.clock;
        self.entries.get_mut(&block).map(|entry| {
            entry.stamp = clock;
            entry.data.as_slice()
        })
    }

    /// Bloğu önbelleğe koyar. `dirty` doğruysa kirli işaretlenir (önceden kirliyse kirli kalır). Dolu önbellekte en eski blok atılır;
    /// atılan blok KİRLİYSE (blok numarası, veri) olarak döner ve çağıran diske yazmalıdır.
    fn put(&mut self, block: u32, data: &[u8], capacity: usize, dirty: bool) -> Option<(u32, Vec<u8>)> {
        self.clock += 1;
        let mut evicted = None;
        if !self.entries.contains_key(&block) && self.entries.len() >= capacity {
            if let Some(oldest) = self.entries.iter().min_by_key(|(_, entry)| entry.stamp).map(|(&key, _)| key) {
                if let Some(entry) = self.entries.remove(&oldest) {
                    if entry.dirty {
                        DIRTY_BLOCKS.fetch_sub(1, Ordering::Relaxed);
                        evicted = Some((oldest, entry.data));
                    }
                }
            }
        }
        let stamp = self.clock;
        match self.entries.get_mut(&block) {
            Some(entry) => {
                entry.data.clear();
                entry.data.extend_from_slice(data);
                entry.stamp = stamp;
                if dirty && !entry.dirty {
                    entry.dirty = true;
                    DIRTY_BLOCKS.fetch_add(1, Ordering::Relaxed);
                }
            }
            None => {
                if dirty {
                    DIRTY_BLOCKS.fetch_add(1, Ordering::Relaxed);
                }
                self.entries.insert(block, CachedBlock { data: data.to_vec(), stamp, dirty });
            }
        }
        if dirty {
            DIRTY_SINCE.compare_exchange(0, crate::pit::ticks().max(1), Ordering::Relaxed, Ordering::Relaxed).ok();
        }
        evicted
    }

    /// Bloğu önbellekten atar (kirliyse veri KAYBOLUR: yalnızca doğrudan diske yazılmış bloklar için).
    fn remove(&mut self, block: u32) {
        if let Some(entry) = self.entries.remove(&block) {
            if entry.dirty {
                DIRTY_BLOCKS.fetch_sub(1, Ordering::Relaxed);
            }
        }
    }
}

fn le16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn le32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
}

fn put16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn align4(value: usize) -> usize {
    (value + 3) & !3
}

fn io<T>(result: Result<T, BlockError>) -> Result<T, Errno> {
    result.map_err(|_| EIO)
}

/// Bir i-node'un ilk 128 baytı (rev 0 düzeni); kalanı (varsa) okunup yazılırken korunur.
#[derive(Clone)]
struct Inode {
    raw: [u8; INODE_RAW_SIZE],
}

impl Inode {
    fn zeroed() -> Self {
        Self { raw: [0; INODE_RAW_SIZE] }
    }

    fn mode(&self) -> u16 {
        le16(&self.raw, 0)
    }
    fn set_mode(&mut self, value: u16) {
        put16(&mut self.raw, 0, value);
    }
    fn size(&self) -> u32 {
        le32(&self.raw, 4)
    }
    fn set_size(&mut self, value: u32) {
        put32(&mut self.raw, 4, value);
    }
    fn mtime(&self) -> u32 {
        le32(&self.raw, 16)
    }
    /// Erişim, değişiklik (inode) ve düzenleme zamanlarını aynı değere ayarlar.
    fn set_times(&mut self, seconds: u32) {
        put32(&mut self.raw, 8, seconds);
        put32(&mut self.raw, 12, seconds);
        put32(&mut self.raw, 16, seconds);
    }
    fn links(&self) -> u16 {
        le16(&self.raw, 26)
    }
    fn set_links(&mut self, value: u16) {
        put16(&mut self.raw, 26, value);
    }
    /// 512 baytlık birimlerle ayrılmış blok sayısı.
    fn sectors(&self) -> u32 {
        le32(&self.raw, 28)
    }
    fn set_sectors(&mut self, value: u32) {
        put32(&mut self.raw, 28, value);
    }
    fn block(&self, index: usize) -> u32 {
        le32(&self.raw, 40 + 4 * index)
    }
    fn set_block(&mut self, index: usize, value: u32) {
        put32(&mut self.raw, 40 + 4 * index, value);
    }
    fn is_dir(&self) -> bool {
        self.mode() & S_IFMT == S_IFDIR
    }
}

struct Group {
    block_bitmap: u32,
    inode_bitmap: u32,
    inode_table: u32,
    free_blocks: u16,
    free_inodes: u16,
    used_dirs: u16,
}

struct State {
    block_size: usize,
    first_data_block: u32,
    blocks_count: u32,
    inodes_per_group: u32,
    blocks_per_group: u32,
    inode_size: usize,
    filetype: bool,
    free_blocks: u32,
    free_inodes: u32,
    groups: Vec<Group>,
    cache: RefCell<BlockCache>,
    /// Süperbloğun ilk sektörünün bellekteki kopyası (boş sayaçlar güncellenirken diskten yeniden okunmasın).
    superblock_sector: RefCell<Vec<u8>>,
    /// Süperblok sayaçları bellekte güncellendi ama diske yazılmadı (geri yazma kipi).
    superblock_dirty: core::cell::Cell<bool>,
}

pub struct Ext2 {
    state: Mutex<State>,
}

impl Ext2 {
    /// Blok aygıtındaki ext2 imajını bağlar; desteklenmeyen/bozuk imajda `Err`.
    pub fn mount() -> Result<Self, Errno> {
        let mut superblock = vec![0u8; 1024];
        io(blockdev::read((SUPERBLOCK_OFFSET / SECTOR_SIZE) as u64, &mut superblock))?;
        if le16(&superblock, 56) != MAGIC {
            return Err(EINVAL);
        }
        let revision = le32(&superblock, 76);
        let (inode_size, incompat, ro_compat) = if revision >= 1 {
            (le16(&superblock, 88) as usize, le32(&superblock, 96), le32(&superblock, 100))
        } else {
            (INODE_RAW_SIZE, 0, 0)
        };
        if incompat & !INCOMPAT_FILETYPE != 0 || ro_compat & !(RO_COMPAT_SPARSE_SUPER | RO_COMPAT_LARGE_FILE) != 0 {
            return Err(EINVAL);
        }
        let block_size = 1024usize << le32(&superblock, 24);
        if block_size > 4096 || inode_size < INODE_RAW_SIZE || inode_size > block_size {
            return Err(EINVAL);
        }
        let blocks_count = le32(&superblock, 4);
        let first_data_block = le32(&superblock, 20);
        let blocks_per_group = le32(&superblock, 32);
        let inodes_per_group = le32(&superblock, 40);
        if blocks_per_group == 0 || inodes_per_group == 0 {
            return Err(EINVAL);
        }
        let group_count = (blocks_count - first_data_block).div_ceil(blocks_per_group) as usize;

        let mut state = State {
            block_size,
            first_data_block,
            blocks_count,
            inodes_per_group,
            blocks_per_group,
            inode_size,
            filetype: incompat & INCOMPAT_FILETYPE != 0,
            free_blocks: le32(&superblock, 12),
            free_inodes: le32(&superblock, 16),
            groups: Vec::new(),
            cache: RefCell::new(BlockCache::new()),
            superblock_sector: RefCell::new(superblock[..SECTOR_SIZE].to_vec()),
            superblock_dirty: core::cell::Cell::new(false),
        };

        let table_blocks = (group_count * GROUP_DESCRIPTOR_SIZE).div_ceil(block_size);
        let mut table = vec![0u8; block_size];
        for index in 0..table_blocks {
            state.read_block(first_data_block + 1 + index as u32, &mut table)?;
            for entry in 0..block_size / GROUP_DESCRIPTOR_SIZE {
                if state.groups.len() == group_count {
                    break;
                }
                let at = entry * GROUP_DESCRIPTOR_SIZE;
                state.groups.push(Group {
                    block_bitmap: le32(&table, at),
                    inode_bitmap: le32(&table, at + 4),
                    inode_table: le32(&table, at + 8),
                    free_blocks: le16(&table, at + 12),
                    free_inodes: le16(&table, at + 14),
                    used_dirs: le16(&table, at + 16),
                });
            }
        }
        Ok(Self { state: Mutex::new(state) })
    }
}

impl State {
    fn sectors_per_block(&self) -> u64 {
        (self.block_size / SECTOR_SIZE) as u64
    }

    fn cache_capacity(&self) -> usize {
        CACHE_BYTES / self.block_size
    }

    fn read_block(&self, block: u32, buffer: &mut [u8]) -> Result<(), Errno> {
        let cacheable = CACHE_ENABLED.load(Ordering::Relaxed) && buffer.len() == self.block_size;
        if CACHE_CLEAR.swap(false, Ordering::Relaxed) {
            self.flush_dirty()?; // kirli veri atılmadan önce diske
            self.cache.borrow_mut().entries.clear();
        }
        if cacheable {
            if let Some(data) = self.cache.borrow_mut().get(block) {
                buffer.copy_from_slice(data);
                CACHE_HITS.fetch_add(1, Ordering::Relaxed);
                return Ok(());
            }
            CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
        }
        io(blockdev::read(block as u64 * self.sectors_per_block(), buffer))?;
        if cacheable {
            let evicted = self.cache.borrow_mut().put(block, buffer, self.cache_capacity(), false);
            self.write_evicted(evicted)?;
        }
        Ok(())
    }

    /// Önbellekten atılan kirli bloğu diske yazar.
    fn write_evicted(&self, evicted: Option<(u32, Vec<u8>)>) -> Result<(), Errno> {
        if let Some((block, data)) = evicted {
            io(blockdev::write(block as u64 * self.sectors_per_block(), &data))?;
        }
        Ok(())
    }

    fn write_back_enabled(&self) -> bool {
        WRITE_BACK.load(Ordering::Relaxed) && CACHE_ENABLED.load(Ordering::Relaxed)
    }

    /// Geri yazma kipinde bloğu yalnızca önbellekte kirli işaretler; yazma-geçişli kipte (ya da önbellek kapalıyken) önce diske yazar
    /// (kapalıyken eski kopya atılır ki açılınca bayat veri görünmesin).
    fn write_block(&self, block: u32, buffer: &[u8]) -> Result<(), Errno> {
        if self.write_back_enabled() && buffer.len() == self.block_size {
            let evicted = self.cache.borrow_mut().put(block, buffer, self.cache_capacity(), true);
            return self.write_evicted(evicted);
        }
        io(blockdev::write(block as u64 * self.sectors_per_block(), buffer))?;
        let mut cache = self.cache.borrow_mut();
        if CACHE_ENABLED.load(Ordering::Relaxed) && buffer.len() == self.block_size {
            let evicted = cache.put(block, buffer, self.cache_capacity(), false);
            drop(cache);
            self.write_evicted(evicted)?;
        } else {
            cache.remove(block);
        }
        Ok(())
    }

    /// Kirli blokları (ve bekleyen süperblok sayaçlarını) diske yazar: blok numarasına göre sıralı, bitişik bloklar tek istekte
    /// (en çok bir aygıt sayfası = 4 KiB) birleştirilir. Sonra hepsi temiz sayılır.
    fn flush_dirty(&self) -> Result<(), Errno> {
        let per_request = (blockdev::MAX_TRANSFER_BYTES / self.block_size).max(1);
        let mut cache = self.cache.borrow_mut();
        let dirty: Vec<u32> = cache.entries.iter().filter(|(_, entry)| entry.dirty).map(|(&block, _)| block).collect();
        let mut index = 0;
        while index < dirty.len() {
            let mut run = 1;
            while index + run < dirty.len() && run < per_request && dirty[index + run] == dirty[index] + run as u32 {
                run += 1;
            }
            let mut buffer = Vec::with_capacity(run * self.block_size);
            for block in &dirty[index..index + run] {
                buffer.extend_from_slice(&cache.entries[block].data);
            }
            io(blockdev::write(dirty[index] as u64 * self.sectors_per_block(), &buffer))?;
            for block in &dirty[index..index + run] {
                if let Some(entry) = cache.entries.get_mut(block) {
                    entry.dirty = false;
                }
            }
            DIRTY_BLOCKS.fetch_sub(run as u64, Ordering::Relaxed);
            index += run;
        }
        drop(cache);
        if self.superblock_dirty.replace(false) {
            let sector = self.superblock_sector.borrow();
            io(blockdev::write((SUPERBLOCK_OFFSET / SECTOR_SIZE) as u64, &sector))?;
        }
        DIRTY_SINCE.store(0, Ordering::Relaxed);
        Ok(())
    }

    fn zero_block(&self, block: u32) -> Result<(), Errno> {
        self.write_block(block, &vec![0u8; self.block_size])
    }

    // ---- sayaçlar ----

    /// Süperbloktaki toplam boş sayaçlarını ve `group` tanımlayıcısını diske yazar.
    fn flush_counts(&self, group: usize) -> Result<(), Errno> {
        let superblock_sector = (SUPERBLOCK_OFFSET / SECTOR_SIZE) as u64;
        {
            let mut sector = self.superblock_sector.borrow_mut();
            put32(&mut sector, 12, self.free_blocks);
            put32(&mut sector, 16, self.free_inodes);
            if self.write_back_enabled() {
                self.superblock_dirty.set(true); // sync'te yazılır
                DIRTY_SINCE.compare_exchange(0, crate::pit::ticks().max(1), Ordering::Relaxed, Ordering::Relaxed).ok();
            } else {
                io(blockdev::write(superblock_sector, &sector))?;
            }
        }
        // Süperblok sektörü doğrudan yazıldı: onu içeren blok önbellekte bayat kalmasın
        self.cache.borrow_mut().remove((SUPERBLOCK_OFFSET / self.block_size) as u32);

        let byte = group * GROUP_DESCRIPTOR_SIZE;
        let block = self.first_data_block + 1 + (byte / self.block_size) as u32;
        let at = byte % self.block_size;
        let mut buffer = vec![0u8; self.block_size];
        self.read_block(block, &mut buffer)?;
        let descriptor = &self.groups[group];
        put16(&mut buffer, at + 12, descriptor.free_blocks);
        put16(&mut buffer, at + 14, descriptor.free_inodes);
        put16(&mut buffer, at + 16, descriptor.used_dirs);
        self.write_block(block, &buffer)
    }

    // ---- bloklar ve i-node'lar için bit eşlemleri ----

    fn alloc_block(&mut self) -> Result<u32, Errno> {
        for group in 0..self.groups.len() {
            if self.groups[group].free_blocks == 0 {
                continue;
            }
            let mut bitmap = vec![0u8; self.block_size];
            self.read_block(self.groups[group].block_bitmap, &mut bitmap)?;
            let group_first = self.first_data_block + group as u32 * self.blocks_per_group;
            let group_blocks = self.blocks_per_group.min(self.blocks_count - group_first) as usize;
            for bit in 0..group_blocks {
                if bitmap[bit / 8] & (1 << (bit % 8)) == 0 {
                    bitmap[bit / 8] |= 1 << (bit % 8);
                    self.write_block(self.groups[group].block_bitmap, &bitmap)?;
                    self.groups[group].free_blocks -= 1;
                    self.free_blocks -= 1;
                    self.flush_counts(group)?;
                    return Ok(group_first + bit as u32);
                }
            }
        }
        Err(ENOSPC)
    }

    fn free_block(&mut self, block: u32) -> Result<(), Errno> {
        let relative = block - self.first_data_block;
        let group = (relative / self.blocks_per_group) as usize;
        let bit = (relative % self.blocks_per_group) as usize;
        let mut bitmap = vec![0u8; self.block_size];
        self.read_block(self.groups[group].block_bitmap, &mut bitmap)?;
        bitmap[bit / 8] &= !(1 << (bit % 8));
        self.write_block(self.groups[group].block_bitmap, &bitmap)?;
        self.groups[group].free_blocks += 1;
        self.free_blocks += 1;
        self.flush_counts(group)
    }

    fn alloc_inode(&mut self, directory: bool) -> Result<u32, Errno> {
        for group in 0..self.groups.len() {
            if self.groups[group].free_inodes == 0 {
                continue;
            }
            let mut bitmap = vec![0u8; self.block_size];
            self.read_block(self.groups[group].inode_bitmap, &mut bitmap)?;
            for bit in 0..self.inodes_per_group as usize {
                if bitmap[bit / 8] & (1 << (bit % 8)) == 0 {
                    bitmap[bit / 8] |= 1 << (bit % 8);
                    self.write_block(self.groups[group].inode_bitmap, &bitmap)?;
                    self.groups[group].free_inodes -= 1;
                    if directory {
                        self.groups[group].used_dirs += 1;
                    }
                    self.free_inodes -= 1;
                    self.flush_counts(group)?;
                    return Ok(group as u32 * self.inodes_per_group + bit as u32 + 1);
                }
            }
        }
        Err(ENOSPC)
    }

    fn free_inode(&mut self, inode: u32, directory: bool) -> Result<(), Errno> {
        let group = ((inode - 1) / self.inodes_per_group) as usize;
        let bit = ((inode - 1) % self.inodes_per_group) as usize;
        let mut bitmap = vec![0u8; self.block_size];
        self.read_block(self.groups[group].inode_bitmap, &mut bitmap)?;
        bitmap[bit / 8] &= !(1 << (bit % 8));
        self.write_block(self.groups[group].inode_bitmap, &bitmap)?;
        self.groups[group].free_inodes += 1;
        if directory {
            self.groups[group].used_dirs = self.groups[group].used_dirs.saturating_sub(1);
        }
        self.free_inodes += 1;
        self.flush_counts(group)
    }

    // ---- i-node okuma/yazma ----

    /// (blok, blok içi ofset) olarak i-node tablosundaki konum.
    fn inode_location(&self, inode: u32) -> Result<(u32, usize), Errno> {
        if inode == 0 {
            return Err(ENOENT);
        }
        let group = ((inode - 1) / self.inodes_per_group) as usize;
        let index = ((inode - 1) % self.inodes_per_group) as usize;
        let descriptor = self.groups.get(group).ok_or(ENOENT)?;
        let byte = index * self.inode_size;
        Ok((descriptor.inode_table + (byte / self.block_size) as u32, byte % self.block_size))
    }

    fn read_inode(&self, inode: u32) -> Result<Inode, Errno> {
        let (block, at) = self.inode_location(inode)?;
        let mut buffer = vec![0u8; self.block_size];
        self.read_block(block, &mut buffer)?;
        let mut result = Inode::zeroed();
        result.raw.copy_from_slice(&buffer[at..at + INODE_RAW_SIZE]);
        Ok(result)
    }

    fn write_inode(&self, inode: u32, value: &Inode) -> Result<(), Errno> {
        let (block, at) = self.inode_location(inode)?;
        let mut buffer = vec![0u8; self.block_size];
        self.read_block(block, &mut buffer)?;
        buffer[at..at + INODE_RAW_SIZE].copy_from_slice(&value.raw);
        self.write_block(block, &buffer)
    }

    // ---- dosya bloğu eşleme ----

    fn sectors_per_fs_block(&self) -> u32 {
        (self.block_size / SECTOR_SIZE) as u32
    }

    /// Mantıksal dosya bloğunun fiziksel bloğu (0 = delik). `allocate` doğruysa eksik bloklar (ve dolaylı tablolar)
    /// ayrılıp sıfırlanır.
    fn map_block(&mut self, inode: &mut Inode, logical: u32, allocate: bool) -> Result<u32, Errno> {
        let per_block = (self.block_size / 4) as u32;
        if logical < DIRECT_BLOCKS {
            let mut block = inode.block(logical as usize);
            if block == 0 && allocate {
                block = self.new_zeroed_block(inode)?;
                inode.set_block(logical as usize, block);
            }
            return Ok(block);
        }
        let logical = logical - DIRECT_BLOCKS;
        if logical < per_block {
            return self.walk(inode, INDIRECT_SLOT, &[logical], allocate);
        }
        let logical = logical - per_block;
        if logical < per_block * per_block {
            return self.walk(inode, DOUBLE_INDIRECT_SLOT, &[logical / per_block, logical % per_block], allocate);
        }
        Err(EFBIG)
    }

    fn new_zeroed_block(&mut self, inode: &mut Inode) -> Result<u32, Errno> {
        let block = self.alloc_block()?;
        self.zero_block(block)?;
        inode.set_sectors(inode.sectors() + self.sectors_per_fs_block());
        Ok(block)
    }

    fn walk(&mut self, inode: &mut Inode, slot: usize, path: &[u32], allocate: bool) -> Result<u32, Errno> {
        let mut table = inode.block(slot);
        if table == 0 {
            if !allocate {
                return Ok(0);
            }
            table = self.new_zeroed_block(inode)?;
            inode.set_block(slot, table);
        }
        for (depth, &index) in path.iter().enumerate() {
            let mut buffer = vec![0u8; self.block_size];
            self.read_block(table, &mut buffer)?;
            let mut next = le32(&buffer, index as usize * 4);
            if next == 0 {
                if !allocate {
                    return Ok(0);
                }
                next = self.new_zeroed_block(inode)?;
                put32(&mut buffer, index as usize * 4, next);
                self.write_block(table, &buffer)?;
            }
            if depth + 1 == path.len() {
                return Ok(next);
            }
            table = next;
        }
        Ok(0)
    }

    /// `block` bir `depth` düzeyli dolaylı ağaçsa altındaki her şeyi ve kendisini serbest bırakır.
    fn free_tree(&mut self, block: u32, depth: u32) -> Result<(), Errno> {
        if depth > 0 {
            let mut buffer = vec![0u8; self.block_size];
            self.read_block(block, &mut buffer)?;
            for index in 0..self.block_size / 4 {
                let child = le32(&buffer, index * 4);
                if child != 0 {
                    self.free_tree(child, depth - 1)?;
                }
            }
        }
        self.free_block(block)
    }

    fn free_all_blocks(&mut self, inode: &mut Inode) -> Result<(), Errno> {
        for index in 0..DIRECT_BLOCKS as usize {
            if inode.block(index) != 0 {
                self.free_block(inode.block(index))?;
                inode.set_block(index, 0);
            }
        }
        for (slot, depth) in [(INDIRECT_SLOT, 1), (DOUBLE_INDIRECT_SLOT, 2), (TRIPLE_INDIRECT_SLOT, 3)] {
            if inode.block(slot) != 0 {
                self.free_tree(inode.block(slot), depth)?;
                inode.set_block(slot, 0);
            }
        }
        inode.set_sectors(0);
        inode.set_size(0);
        Ok(())
    }

    // ---- dizinler ----

    /// Dizin bloğundaki girişler: (blok içi ofset, i-node, kayıt uzunluğu, ad uzunluğu).
    fn entries(&self, buffer: &[u8]) -> Vec<(usize, u32, usize, usize)> {
        let mut result = Vec::new();
        let mut offset = 0;
        while offset + 8 <= self.block_size {
            let inode = le32(buffer, offset);
            let record = le16(buffer, offset + 4) as usize;
            let name_length = buffer[offset + 6] as usize;
            if record < 8 || record % 4 != 0 || offset + record > self.block_size || 8 + name_length > record {
                break; // bozuk giriş: bu bloğun geri kalanı yok sayılır
            }
            result.push((offset, inode, record, name_length));
            offset += record;
        }
        result
    }

    fn dir_block_count(&self, dir: &Inode) -> u32 {
        (dir.size() as usize / self.block_size) as u32
    }

    fn lookup_entry(&mut self, dir: &mut Inode, name: &str) -> Result<Option<u32>, Errno> {
        for logical in 0..self.dir_block_count(dir) {
            let block = self.map_block(dir, logical, false)?;
            if block == 0 {
                continue;
            }
            let mut buffer = vec![0u8; self.block_size];
            self.read_block(block, &mut buffer)?;
            for (offset, inode, _, name_length) in self.entries(&buffer) {
                if inode != 0 && &buffer[offset + 8..offset + 8 + name_length] == name.as_bytes() {
                    return Ok(Some(inode));
                }
            }
        }
        Ok(None)
    }

    fn write_entry(&self, buffer: &mut [u8], offset: usize, inode: u32, record: usize, name: &str, directory: bool) {
        put32(buffer, offset, inode);
        put16(buffer, offset + 4, record as u16);
        buffer[offset + 6] = name.len() as u8;
        buffer[offset + 7] = if !self.filetype {
            0
        } else if directory {
            2
        } else {
            1
        };
        buffer[offset + 8..offset + 8 + name.len()].copy_from_slice(name.as_bytes());
    }

    /// Dizine giriş ekler; yer yoksa dizine yeni bir blok ekler (`dir` değişir, çağıran diske yazmalı).
    fn add_entry(&mut self, dir: &mut Inode, name: &str, inode: u32, directory: bool) -> Result<(), Errno> {
        let needed = align4(8 + name.len());
        for logical in 0..self.dir_block_count(dir) {
            let block = self.map_block(dir, logical, false)?;
            if block == 0 {
                continue;
            }
            let mut buffer = vec![0u8; self.block_size];
            self.read_block(block, &mut buffer)?;
            for (offset, existing, record, name_length) in self.entries(&buffer) {
                let used = if existing == 0 { 0 } else { align4(8 + name_length) };
                if record - used >= needed {
                    if existing == 0 {
                        self.write_entry(&mut buffer, offset, inode, record, name, directory);
                    } else {
                        put16(&mut buffer, offset + 4, used as u16);
                        self.write_entry(&mut buffer, offset + used, inode, record - used, name, directory);
                    }
                    return self.write_block(block, &buffer);
                }
            }
        }
        let logical = self.dir_block_count(dir);
        let block = self.map_block(dir, logical, true)?;
        let mut buffer = vec![0u8; self.block_size];
        self.write_entry(&mut buffer, 0, inode, self.block_size, name, directory);
        self.write_block(block, &buffer)?;
        dir.set_size(dir.size() + self.block_size as u32);
        Ok(())
    }

    /// Girişi siler: önceki girişin kaydına katar, bloktaki ilk girişse i-node'unu 0 yapar.
    fn remove_entry(&mut self, dir: &mut Inode, name: &str) -> Result<u32, Errno> {
        for logical in 0..self.dir_block_count(dir) {
            let block = self.map_block(dir, logical, false)?;
            if block == 0 {
                continue;
            }
            let mut buffer = vec![0u8; self.block_size];
            self.read_block(block, &mut buffer)?;
            let mut previous: Option<(usize, usize)> = None;
            for (offset, inode, record, name_length) in self.entries(&buffer) {
                if inode != 0 && &buffer[offset + 8..offset + 8 + name_length] == name.as_bytes() {
                    match previous {
                        Some((previous_offset, previous_record)) => put16(&mut buffer, previous_offset + 4, (previous_record + record) as u16),
                        None => put32(&mut buffer, offset, 0),
                    }
                    self.write_block(block, &buffer)?;
                    return Ok(inode);
                }
                previous = Some((offset, record));
            }
        }
        Err(ENOENT)
    }

    fn is_empty_dir(&mut self, dir: &mut Inode) -> Result<bool, Errno> {
        for logical in 0..self.dir_block_count(dir) {
            let block = self.map_block(dir, logical, false)?;
            if block == 0 {
                continue;
            }
            let mut buffer = vec![0u8; self.block_size];
            self.read_block(block, &mut buffer)?;
            for (offset, inode, _, name_length) in self.entries(&buffer) {
                let name = &buffer[offset + 8..offset + 8 + name_length];
                if inode != 0 && name != b"." && name != b".." {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Mantıksal bloğun eşlemesini siler (doğrudan işaretçi ya da dolaylı tablodaki giriş); bloğun kendisini
    /// serbest bırakmak çağıranın işi. Boşalan dolaylı tablolar bırakılır (e2fsck için geçerli).
    fn clear_mapping(&mut self, inode: &mut Inode, logical: u32) -> Result<(), Errno> {
        let per_block = (self.block_size / 4) as u32;
        if logical < DIRECT_BLOCKS {
            inode.set_block(logical as usize, 0);
            return Ok(());
        }
        let logical = logical - DIRECT_BLOCKS;
        let (slot, path): (usize, Vec<u32>) = if logical < per_block {
            (INDIRECT_SLOT, vec![logical])
        } else {
            let logical = logical - per_block;
            if logical >= per_block * per_block {
                return Err(EFBIG);
            }
            (DOUBLE_INDIRECT_SLOT, vec![logical / per_block, logical % per_block])
        };
        let mut table = inode.block(slot);
        for (depth, &index) in path.iter().enumerate() {
            if table == 0 {
                return Ok(());
            }
            let mut buffer = vec![0u8; self.block_size];
            self.read_block(table, &mut buffer)?;
            if depth + 1 == path.len() {
                put32(&mut buffer, index as usize * 4, 0);
                return self.write_block(table, &buffer);
            }
            table = le32(&buffer, index as usize * 4);
        }
        Ok(())
    }

    /// `ftruncate`: kısaltırken artan blokları serbest bırakır ve son bloğun kuyruğunu sıfırlar (sonradan
    /// uzatılırsa eski veri görünmesin); uzatırken yalnızca boyut artar (boşluklu dosya, okununca sıfır).
    fn set_size_data(&mut self, number: u32, size: u64) -> Result<(), Errno> {
        let mut inode = self.read_inode(number)?;
        if inode.is_dir() {
            return Err(EISDIR);
        }
        if size > u32::MAX as u64 {
            return Err(EFBIG);
        }
        let old_size = inode.size() as u64;
        if size == 0 {
            self.free_all_blocks(&mut inode)?;
        } else if size < old_size {
            let block_size = self.block_size as u64;
            let keep_blocks = size.div_ceil(block_size) as u32;
            let old_blocks = old_size.div_ceil(block_size) as u32;
            for logical in keep_blocks..old_blocks {
                let block = self.map_block(&mut inode, logical, false)?;
                if block != 0 {
                    self.free_block(block)?;
                    inode.set_sectors(inode.sectors().saturating_sub(self.sectors_per_fs_block()));
                    self.clear_mapping(&mut inode, logical)?;
                }
            }
            let tail = (size % block_size) as usize;
            if tail != 0 {
                let block = self.map_block(&mut inode, keep_blocks - 1, false)?;
                if block != 0 {
                    let mut buffer = vec![0u8; self.block_size];
                    self.read_block(block, &mut buffer)?;
                    buffer[tail..].fill(0);
                    self.write_block(block, &buffer)?;
                }
            }
            inode.set_size(size as u32);
        } else {
            inode.set_size(size as u32);
        }
        inode.set_times(time::now() as u32);
        self.write_inode(number, &inode)
    }

    /// `dir` dizininin altında `target` i-node'u var mı (".." zincirini köke kadar izleyerek)? Dizini kendi altına
    /// taşımayı engellemek için: `target`, `start`'ın atası mı diye bakılır.
    fn is_ancestor_or_same(&mut self, target: u32, start: u32) -> Result<bool, Errno> {
        let mut current = start;
        for _ in 0..4096 {
            if current == target {
                return Ok(true);
            }
            if current == ROOT_INODE {
                return Ok(false);
            }
            let mut inode = self.read_inode(current)?;
            match self.lookup_entry(&mut inode, "..")? {
                Some(parent) if parent != current => current = parent,
                _ => return Ok(false),
            }
        }
        Err(EIO)
    }

    /// Dizin girişlerinde ".." kaydının i-node'unu `parent` yapar.
    fn set_parent_entry(&mut self, dir: &mut Inode, parent: u32) -> Result<(), Errno> {
        for logical in 0..self.dir_block_count(dir) {
            let block = self.map_block(dir, logical, false)?;
            if block == 0 {
                continue;
            }
            let mut buffer = vec![0u8; self.block_size];
            self.read_block(block, &mut buffer)?;
            for (offset, inode, _, name_length) in self.entries(&buffer) {
                if inode != 0 && &buffer[offset + 8..offset + 8 + name_length] == b".." {
                    put32(&mut buffer, offset, parent);
                    return self.write_block(block, &buffer);
                }
            }
        }
        Err(EIO)
    }

    fn rename_node(&mut self, old_dir: u32, old_name: &str, new_dir: u32, new_name: &str) -> Result<(), Errno> {
        if new_name.is_empty() || new_name.contains('/') || new_name == "." || new_name == ".." || old_name == "." || old_name == ".." {
            return Err(EINVAL);
        }
        if new_name.len() > MAX_NAME {
            return Err(ENAMETOOLONG);
        }
        let mut old_dir_inode = self.read_inode(old_dir)?;
        let moving = self.lookup_entry(&mut old_dir_inode, old_name)?.ok_or(ENOENT)?;
        let mut moving_inode = self.read_inode(moving)?;
        let directory = moving_inode.is_dir();
        let mut new_dir_inode = self.read_inode(new_dir)?;
        if !new_dir_inode.is_dir() {
            return Err(ENOTDIR);
        }
        if directory && self.is_ancestor_or_same(moving, new_dir)? {
            return Err(EINVAL); // dizini kendi altına taşıma
        }
        if let Some(existing) = self.lookup_entry(&mut new_dir_inode, new_name)? {
            if existing == moving {
                return Ok(());
            }
            let existing_inode = self.read_inode(existing)?;
            if existing_inode.is_dir() != directory {
                return Err(if directory { ENOTDIR } else { EISDIR });
            }
            self.remove_node(new_dir, new_name)?; // boş dizin ya da dosya: ebeveyn i-node'u diske yazılır
            new_dir_inode = self.read_inode(new_dir)?;
            old_dir_inode = self.read_inode(old_dir)?;
        }
        let same_dir = old_dir == new_dir;
        if same_dir {
            self.add_entry(&mut old_dir_inode, new_name, moving, directory)?;
            self.remove_entry(&mut old_dir_inode, old_name)?;
            old_dir_inode.set_times(time::now() as u32);
            return self.write_inode(old_dir, &old_dir_inode);
        }
        self.add_entry(&mut new_dir_inode, new_name, moving, directory)?;
        self.remove_entry(&mut old_dir_inode, old_name)?;
        let now = time::now() as u32;
        if directory {
            new_dir_inode.set_links(new_dir_inode.links() + 1);
            old_dir_inode.set_links(old_dir_inode.links().saturating_sub(1));
            self.set_parent_entry(&mut moving_inode, new_dir)?;
            self.write_inode(moving, &moving_inode)?;
        }
        new_dir_inode.set_times(now);
        old_dir_inode.set_times(now);
        self.write_inode(new_dir, &new_dir_inode)?;
        self.write_inode(old_dir, &old_dir_inode)
    }

    // ---- üst düzey işlemler ----

    fn create_node(&mut self, parent: u32, name: &str, kind: Kind) -> Result<u32, Errno> {
        if name.is_empty() || name.contains('/') || name == "." || name == ".." {
            return Err(EINVAL);
        }
        if name.len() > MAX_NAME {
            return Err(ENAMETOOLONG);
        }
        let mut parent_inode = self.read_inode(parent)?;
        if !parent_inode.is_dir() {
            return Err(ENOTDIR);
        }
        if self.lookup_entry(&mut parent_inode, name)?.is_some() {
            return Err(EEXIST);
        }

        let directory = kind == Kind::Dir;
        let number = self.alloc_inode(directory)?;
        let mut inode = Inode::zeroed();
        inode.set_times(time::now() as u32);
        if directory {
            inode.set_mode(S_IFDIR | 0o755);
            inode.set_links(2);
            let block = self.new_zeroed_block(&mut inode)?;
            inode.set_block(0, block);
            inode.set_size(self.block_size as u32);
            let mut buffer = vec![0u8; self.block_size];
            self.write_entry(&mut buffer, 0, number, 12, ".", true);
            self.write_entry(&mut buffer, 12, parent, self.block_size - 12, "..", true);
            self.write_block(block, &buffer)?;
        } else {
            inode.set_mode(S_IFREG | 0o644);
            inode.set_links(1);
        }
        self.write_inode(number, &inode)?;

        if let Err(error) = self.add_entry(&mut parent_inode, name, number, directory) {
            // Geri al: ayrılan blokları ve i-node'u bırak
            let _ = self.free_all_blocks(&mut inode);
            let _ = self.write_inode(number, &Inode::zeroed());
            let _ = self.free_inode(number, directory);
            return Err(error);
        }
        if directory {
            parent_inode.set_links(parent_inode.links() + 1);
        }
        self.write_inode(parent, &parent_inode)?;
        Ok(number)
    }

    fn remove_node(&mut self, parent: u32, name: &str) -> Result<(), Errno> {
        let mut parent_inode = self.read_inode(parent)?;
        if !parent_inode.is_dir() {
            return Err(ENOTDIR);
        }
        let number = self.lookup_entry(&mut parent_inode, name)?.ok_or(ENOENT)?;
        let mut inode = self.read_inode(number)?;
        let directory = inode.is_dir();
        if directory && !self.is_empty_dir(&mut inode)? {
            return Err(ENOTEMPTY);
        }

        self.remove_entry(&mut parent_inode, name)?;
        if directory {
            parent_inode.set_links(parent_inode.links().saturating_sub(1));
        }
        self.write_inode(parent, &parent_inode)?;

        self.free_all_blocks(&mut inode)?;
        self.write_inode(number, &Inode::zeroed())?;
        self.free_inode(number, directory)
    }

    fn read_data(&mut self, number: u32, offset: u64, output: &mut [u8]) -> Result<usize, Errno> {
        let mut inode = self.read_inode(number)?;
        if inode.is_dir() {
            return Err(EISDIR);
        }
        let size = inode.size() as u64;
        if offset >= size {
            return Ok(0);
        }
        let total = output.len().min((size - offset) as usize);
        let mut done = 0;
        while done < total {
            let position = offset as usize + done;
            let logical = (position / self.block_size) as u32;
            let within = position % self.block_size;
            let chunk = (self.block_size - within).min(total - done);
            let block = self.map_block(&mut inode, logical, false)?;
            if block == 0 {
                output[done..done + chunk].fill(0);
            } else {
                let mut buffer = vec![0u8; self.block_size];
                self.read_block(block, &mut buffer)?;
                output[done..done + chunk].copy_from_slice(&buffer[within..within + chunk]);
            }
            done += chunk;
        }
        Ok(total)
    }

    fn write_data(&mut self, number: u32, offset: u64, input: &[u8]) -> Result<usize, Errno> {
        let mut inode = self.read_inode(number)?;
        if inode.is_dir() {
            return Err(EISDIR);
        }
        let end = offset.checked_add(input.len() as u64).filter(|&end| end <= u32::MAX as u64).ok_or(EFBIG)?;
        let mut done = 0;
        let mut failure = None;
        while done < input.len() {
            let position = offset as usize + done;
            let logical = (position / self.block_size) as u32;
            let within = position % self.block_size;
            let chunk = (self.block_size - within).min(input.len() - done);
            let block = match self.map_block(&mut inode, logical, true) {
                Ok(block) => block,
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            };
            let mut buffer = vec![0u8; self.block_size];
            if chunk < self.block_size {
                self.read_block(block, &mut buffer)?;
            }
            buffer[within..within + chunk].copy_from_slice(&input[done..done + chunk]);
            self.write_block(block, &buffer)?;
            done += chunk;
        }
        let written_end = offset + done as u64;
        if written_end > inode.size() as u64 {
            inode.set_size(written_end.min(end) as u32);
        }
        if done > 0 {
            inode.set_times(time::now() as u32);
        }
        self.write_inode(number, &inode)?;
        match failure {
            Some(error) if done == 0 => Err(error),
            _ => Ok(done),
        }
    }
}

impl Filesystem for Ext2 {
    fn fs_type(&self) -> &'static str {
        "ext2"
    }

    fn root(&self) -> InodeId {
        ROOT_INODE as InodeId
    }

    fn sync(&self) -> Result<(), Errno> {
        self.state.lock().flush_dirty()
    }

    fn lookup(&self, dir: InodeId, name: &str) -> Result<InodeId, Errno> {
        let mut state = self.state.lock();
        let mut inode = state.read_inode(dir as u32)?;
        if !inode.is_dir() {
            return Err(ENOTDIR);
        }
        state.lookup_entry(&mut inode, name)?.map(|found| found as InodeId).ok_or(ENOENT)
    }

    fn stat(&self, inode: InodeId) -> Result<Stat, Errno> {
        let state = self.state.lock();
        let raw = state.read_inode(inode as u32)?;
        Ok(Stat {
            kind: if raw.is_dir() { Kind::Dir } else { Kind::File },
            size: raw.size() as u64,
            mtime: raw.mtime() as u64,
            ino: 0,
            dev: 0,
        })
    }

    fn read(&self, inode: InodeId, offset: u64, buffer: &mut [u8]) -> Result<usize, Errno> {
        self.state.lock().read_data(inode as u32, offset, buffer)
    }

    fn readdir(&self, dir: InodeId, index: usize) -> Result<Option<String>, Errno> {
        let mut state = self.state.lock();
        let mut inode = state.read_inode(dir as u32)?;
        if !inode.is_dir() {
            return Err(ENOTDIR);
        }
        let mut seen = 0;
        for logical in 0..state.dir_block_count(&inode) {
            let block = state.map_block(&mut inode, logical, false)?;
            if block == 0 {
                continue;
            }
            let mut buffer = vec![0u8; state.block_size];
            state.read_block(block, &mut buffer)?;
            for (offset, entry, _, name_length) in state.entries(&buffer) {
                let name = &buffer[offset + 8..offset + 8 + name_length];
                if entry == 0 || name == b"." || name == b".." {
                    continue;
                }
                if seen == index {
                    return Ok(Some(String::from_utf8_lossy(name).into_owned()));
                }
                seen += 1;
            }
        }
        Ok(None)
    }

    fn write(&self, inode: InodeId, offset: u64, buffer: &[u8]) -> Result<usize, Errno> {
        self.state.lock().write_data(inode as u32, offset, buffer)
    }

    fn create(&self, dir: InodeId, name: &str, kind: Kind) -> Result<InodeId, Errno> {
        if !matches!(kind, Kind::File | Kind::Dir) {
            return Err(EINVAL);
        }
        self.state.lock().create_node(dir as u32, name, kind).map(|number| number as InodeId)
    }

    fn unlink(&self, dir: InodeId, name: &str) -> Result<(), Errno> {
        self.state.lock().remove_node(dir as u32, name)
    }

    fn truncate(&self, inode: InodeId) -> Result<(), Errno> {
        let mut state = self.state.lock();
        let mut raw = state.read_inode(inode as u32)?;
        if raw.is_dir() {
            return Err(EISDIR);
        }
        state.free_all_blocks(&mut raw)?;
        raw.set_times(time::now() as u32);
        state.write_inode(inode as u32, &raw)
    }

    fn set_size(&self, inode: InodeId, size: u64) -> Result<(), Errno> {
        self.state.lock().set_size_data(inode as u32, size)
    }

    fn set_mtime(&self, inode: InodeId, seconds: u64) -> Result<(), Errno> {
        let state = self.state.lock();
        let mut raw = state.read_inode(inode as u32)?;
        raw.set_times(seconds.min(u32::MAX as u64) as u32);
        state.write_inode(inode as u32, &raw)
    }

    fn rename(&self, old_dir: InodeId, old_name: &str, new_dir: InodeId, new_name: &str) -> Result<(), Errno> {
        self.state.lock().rename_node(old_dir as u32, old_name, new_dir as u32, new_name)
    }
}
