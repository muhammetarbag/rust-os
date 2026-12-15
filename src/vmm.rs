use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::boot;
use crate::pmm;

pub const PRESENT: u64 = 1;
pub const WRITABLE: u64 = 1 << 1;
pub const USER: u64 = 1 << 2;
const HUGE: u64 = 1 << 7;
/// İşletim sistemine ayrılmış bit 9: sayfa copy-on-write. Sayfa yazılabilir olması gerekirken (fork sonrası)
/// paylaşıldığı için salt okunur eşlenmiştir; ilk yazma sayfa hatası verir ve kopyalanır.
pub const COPY_ON_WRITE: u64 = 1 << 9;
pub const NO_EXECUTE: u64 = 1 << 63;

const ADDRESS_MASK: u64 = 0x000f_ffff_ffff_f000;
const HUGE_1G_MASK: u64 = 0x000f_ffff_c000_0000;
const HUGE_2M_MASK: u64 = 0x000f_ffff_ffe0_0000;
const EFER: u32 = 0xC000_0080;
const EFER_NXE: u64 = 1 << 11;

const ENTRIES: usize = 512;
const KERNEL_HALF_START: usize = 256;

static NX_ENABLED: AtomicBool = AtomicBool::new(false);
static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, PartialEq, Eq)]
pub enum MapError {
    Unaligned,
    AlreadyMapped,
    NotMapped,
    HugePageInTheWay,
    OutOfMemory,
}

fn read_msr(msr: u32) -> u64 {
    let (low, high): (u32, u32);
    unsafe { asm!("rdmsr", in("ecx") msr, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags)) };
    ((high as u64) << 32) | low as u64
}

fn read_cr3() -> u64 {
    let value: u64;
    unsafe { asm!("mov {}, cr3", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value
}

fn write_cr3(value: u64) {
    unsafe { asm!("mov cr3, {}", in(reg) value, options(nostack, preserves_flags)) };
}

fn invalidate(virt: u64) {
    crate::smp::tlb_shootdown(virt);
}

/// Açılıştaki (Limine'in kurduğu) sayfa tablosunu "kernel adres alanı" olarak kaydeder.
/// Süreçlerin adres alanları bunun üst yarısını (kernel yarısı) paylaşır.
pub fn init() {
    NX_ENABLED.store(read_msr(EFER) & EFER_NXE != 0, Ordering::Relaxed);
    KERNEL_ROOT.store(read_cr3() & ADDRESS_MASK, Ordering::Relaxed);
}

pub fn nx_enabled() -> bool {
    NX_ENABLED.load(Ordering::Relaxed)
}

fn table(phys: u64) -> *mut u64 {
    boot::phys_to_virt(phys) as *mut u64
}

fn indices(virt: u64) -> [usize; 4] {
    [
        ((virt >> 39) & 0x1FF) as usize,
        ((virt >> 30) & 0x1FF) as usize,
        ((virt >> 21) & 0x1FF) as usize,
        ((virt >> 12) & 0x1FF) as usize,
    ]
}

fn alloc_table() -> Result<u64, MapError> {
    let frame = pmm::alloc_frame().ok_or(MapError::OutOfMemory)?;
    unsafe { core::ptr::write_bytes(table(frame), 0, ENTRIES) };
    Ok(frame)
}

/// Bir sayfa tablosu hiyerarşisinin kökü (PML4). Kullanıcı adres alanlarında yalnızca alt yarı
/// (0-255. girişler) sürece aittir; üst yarı kernel ile paylaşılır ve yok edilirken dokunulmaz.
#[derive(Clone, Copy)]
pub struct AddressSpace {
    root: u64,
}

impl AddressSpace {
    pub fn identity(&self) -> u64 {
        self.root
    }

    /// Açılış (kernel) adres alanı.
    pub fn kernel() -> Self {
        Self {
            root: KERNEL_ROOT.load(Ordering::Relaxed),
        }
    }

    /// Boş kullanıcı yarısı ve kernel adres alanıyla paylaşılan üst yarıyla yeni bir adres alanı.
    /// Not: Üst yarıda sonradan yeni bir PML4 girişi oluşturulursa mevcut adres alanlarına yansımaz;
    /// bu yüzden kernel haritaları (heap vb.) süreçler oluşturulmadan önce kurulmalı.
    pub fn new() -> Result<Self, MapError> {
        let root = alloc_table()?;
        let kernel = table(Self::kernel().root);
        let new = table(root);
        for index in KERNEL_HALF_START..ENTRIES {
            unsafe { new.add(index).write(kernel.add(index).read()) };
        }
        Ok(Self { root })
    }

    pub fn activate(&self) {
        write_cr3(self.root);
    }

    pub fn is_current(&self) -> bool {
        read_cr3() & ADDRESS_MASK == self.root
    }

    /// `virt` sayfasını `phys` çerçevesine eşler. Eksik ara tablolar PMM'den alınır.
    /// `USER` bayrağı verilirse ara tablolara da yayılır.
    pub fn map(&self, virt: u64, phys: u64, flags: u64) -> Result<(), MapError> {
        if virt % pmm::FRAME_SIZE != 0 || phys % pmm::FRAME_SIZE != 0 {
            return Err(MapError::Unaligned);
        }
        let flags = if nx_enabled() { flags } else { flags & !NO_EXECUTE };
        let table_flags = PRESENT | WRITABLE | (flags & USER);
        let indices = indices(virt);
        let mut current = self.root;

        for &index in &indices[..3] {
            let entry_ptr = unsafe { table(current).add(index) };
            let mut entry = unsafe { entry_ptr.read() };
            if entry & PRESENT == 0 {
                entry = alloc_table()? | table_flags;
                unsafe { entry_ptr.write(entry) };
            } else if entry & HUGE != 0 {
                return Err(MapError::HugePageInTheWay);
            } else if entry & table_flags != table_flags {
                entry |= table_flags;
                unsafe { entry_ptr.write(entry) };
            }
            current = entry & ADDRESS_MASK;
        }

        let entry_ptr = unsafe { table(current).add(indices[3]) };
        if unsafe { entry_ptr.read() } & PRESENT != 0 {
            return Err(MapError::AlreadyMapped);
        }
        unsafe { entry_ptr.write(phys | flags | PRESENT) };
        if self.is_current() {
            invalidate(virt);
        }
        Ok(())
    }

    /// Var olan bir eşlemenin bayraklarını (yazılabilir, çalıştırılabilir...) değiştirir.
    pub fn set_flags(&self, virt: u64, flags: u64) -> Result<(), MapError> {
        self.set_flags_no_flush(virt, flags)?;
        if self.is_current() {
            invalidate(virt);
        }
        Ok(())
    }

    pub(crate) fn set_flags_no_flush(&self, virt: u64, flags: u64) -> Result<(), MapError> {
        if virt % pmm::FRAME_SIZE != 0 {
            return Err(MapError::Unaligned);
        }
        let flags = if nx_enabled() { flags } else { flags & !NO_EXECUTE };
        let indices = indices(virt);
        let mut current = self.root;
        for &index in &indices[..3] {
            let entry_ptr = unsafe { table(current).add(index) };
            let mut entry = unsafe { entry_ptr.read() };
            if entry & PRESENT == 0 {
                return Err(MapError::NotMapped);
            }
            if entry & HUGE != 0 {
                return Err(MapError::HugePageInTheWay);
            }
            if flags & USER != 0 && entry & USER == 0 {
                entry |= USER;
                unsafe { entry_ptr.write(entry) };
            }
            current = entry & ADDRESS_MASK;
        }
        let entry_ptr = unsafe { table(current).add(indices[3]) };
        let entry = unsafe { entry_ptr.read() };
        if entry & PRESENT == 0 {
            return Err(MapError::NotMapped);
        }
        let phys = entry & ADDRESS_MASK;
        let flags = if flags & WRITABLE != 0 && pmm::is_shared(phys) {
            (flags & !WRITABLE) | COPY_ON_WRITE
        } else {
            flags & !COPY_ON_WRITE
        };
        unsafe { entry_ptr.write((entry & ADDRESS_MASK) | flags | PRESENT) };
        Ok(())
    }

    /// `virt` sayfasının sayfa tablosu girişine işaretçi (sayfa eşlenmemişse `None`; büyük sayfalar desteklenmez).
    fn leaf_entry(&self, virt: u64) -> Option<*mut u64> {
        let indices = indices(virt);
        let mut current = self.root;
        for &index in &indices[..3] {
            let entry = unsafe { table(current).add(index).read() };
            if entry & PRESENT == 0 || entry & HUGE != 0 {
                return None;
            }
            current = entry & ADDRESS_MASK;
        }
        let entry_ptr = unsafe { table(current).add(indices[3]) };
        (unsafe { entry_ptr.read() } & PRESENT != 0).then_some(entry_ptr)
    }

    /// Copy-on-write bir sayfaya yazma girişimi: çerçeve paylaşılıyorsa kopyalanır, değilse yalnızca
    /// yazma izni geri verilir. Sayfa COW değilse `Ok(false)`; bellek yoksa `Err`.
    pub fn break_copy_on_write(&self, virt: u64) -> Result<bool, MapError> {
        let page = virt & !(pmm::FRAME_SIZE - 1);
        let Some(entry_ptr) = self.leaf_entry(page) else {
            return Ok(false);
        };
        let entry = unsafe { entry_ptr.read() };
        if entry & COPY_ON_WRITE == 0 {
            return Ok(false);
        }
        let old = entry & ADDRESS_MASK;
        let flags = entry & !ADDRESS_MASK & !COPY_ON_WRITE;
        if pmm::is_shared(old) {
            let new = pmm::alloc_frame().ok_or(MapError::OutOfMemory)?;
            unsafe { core::ptr::copy_nonoverlapping(boot::phys_to_virt(old), boot::phys_to_virt(new), pmm::FRAME_SIZE as usize) };
            unsafe { entry_ptr.write(new | flags | WRITABLE) };
            pmm::free_frame(old); // bir sahibi daha azalır
        } else {
            unsafe { entry_ptr.write(old | flags | WRITABLE) };
        }
        if self.is_current() {
            invalidate(page);
        }
        Ok(true)
    }

    /// Eşlemeyi kaldırır ve eşlenmiş çerçevenin fiziksel adresini döndürür.
    /// Ara tablolar serbest bırakılmaz.
    pub fn unmap(&self, virt: u64) -> Result<u64, MapError> {
        if virt % pmm::FRAME_SIZE != 0 {
            return Err(MapError::Unaligned);
        }
        let indices = indices(virt);
        let mut current = self.root;

        for &index in &indices[..3] {
            let entry = unsafe { table(current).add(index).read() };
            if entry & PRESENT == 0 {
                return Err(MapError::NotMapped);
            }
            if entry & HUGE != 0 {
                return Err(MapError::HugePageInTheWay);
            }
            current = entry & ADDRESS_MASK;
        }

        let entry_ptr = unsafe { table(current).add(indices[3]) };
        let entry = unsafe { entry_ptr.read() };
        if entry & PRESENT == 0 {
            return Err(MapError::NotMapped);
        }
        unsafe { entry_ptr.write(0) };
        if self.is_current() {
            invalidate(virt);
        }
        Ok(entry & ADDRESS_MASK)
    }

    /// Sanal adresi fiziksel adrese ve eşlemenin bayraklarına çevirir (1 GiB ve 2 MiB'lik
    /// büyük sayfalar dahil). Bayraklar, yolun tamamının birleşimidir: yazılabilir ve
    /// kullanıcı erişimi için her seviyenin izin vermesi gerekir.
    pub fn lookup(&self, virt: u64) -> Option<(u64, u64)> {
        let indices = indices(virt);
        let mut current = self.root;
        let mut allowed = WRITABLE | USER;

        for (level, &index) in indices.iter().enumerate() {
            let entry = unsafe { table(current).add(index).read() };
            if entry & PRESENT == 0 {
                return None;
            }
            allowed &= entry;
            let flags = (entry & (NO_EXECUTE | COPY_ON_WRITE)) | allowed;
            if level == 1 && entry & HUGE != 0 {
                return Some(((entry & HUGE_1G_MASK) | (virt & 0x3FFF_FFFF), flags));
            }
            if level == 2 && entry & HUGE != 0 {
                return Some(((entry & HUGE_2M_MASK) | (virt & 0x1F_FFFF), flags));
            }
            if level == 3 {
                return Some(((entry & ADDRESS_MASK) | (virt & 0xFFF), flags));
            }
            current = entry & ADDRESS_MASK;
        }
        None
    }

    pub fn translate(&self, virt: u64) -> Option<u64> {
        self.lookup(virt).map(|(phys, _)| phys)
    }

    /// Kullanıcı yarısındaki tüm eşlenmiş sayfalar için `f(sanal, fiziksel, bayraklar)` çağırır.
    fn for_each_user_page(&self, mut f: impl FnMut(u64, u64, u64)) {
        self.for_each_user_entry(|virt, entry_ptr| {
            let entry = unsafe { entry_ptr.read() };
            f(virt, entry & ADDRESS_MASK, entry & !ADDRESS_MASK);
        });
    }

    /// Kullanıcı yarısındaki tüm eşlenmiş sayfalar için `f(sanal, yaprak girişine işaretçi)` çağırır.
    fn for_each_user_entry(&self, mut f: impl FnMut(u64, *mut u64)) {
        for i0 in 0..KERNEL_HALF_START {
            let e0 = unsafe { table(self.root).add(i0).read() };
            if e0 & PRESENT == 0 {
                continue;
            }
            for i1 in 0..ENTRIES {
                let e1 = unsafe { table(e0 & ADDRESS_MASK).add(i1).read() };
                if e1 & PRESENT == 0 || e1 & HUGE != 0 {
                    continue;
                }
                for i2 in 0..ENTRIES {
                    let e2 = unsafe { table(e1 & ADDRESS_MASK).add(i2).read() };
                    if e2 & PRESENT == 0 || e2 & HUGE != 0 {
                        continue;
                    }
                    for i3 in 0..ENTRIES {
                        let entry_ptr = unsafe { table(e2 & ADDRESS_MASK).add(i3) };
                        if unsafe { entry_ptr.read() } & PRESENT != 0 {
                            let virt = ((i0 as u64) << 39) | ((i1 as u64) << 30) | ((i2 as u64) << 21) | ((i3 as u64) << 12);
                            f(virt, entry_ptr);
                        }
                    }
                }
            }
        }
    }

    /// Kullanıcı yarısının copy-on-write kopyası (`fork` için): sayfa tabloları yeni oluşturulur ama
    /// veri çerçeveleri paylaşılır. Yazılabilir sayfalar hem ebeveynde hem çocukta salt okunur + COW
    /// işaretlenir; ilk yazan taraf sayfa hatasıyla kendi kopyasını alır.
    pub fn duplicate(&self) -> Result<Self, MapError> {
        let copy = Self::new()?;
        let mut result = Ok(());
        self.for_each_user_entry(|virt, entry_ptr| {
            if result.is_err() {
                return;
            }
            let mut entry = unsafe { entry_ptr.read() };
            if entry & WRITABLE != 0 {
                entry = (entry & !WRITABLE) | COPY_ON_WRITE;
                unsafe { entry_ptr.write(entry) };
            }
            let phys = entry & ADDRESS_MASK;
            pmm::share_frame(phys);
            if let Err(error) = copy.map(virt, phys, entry & !ADDRESS_MASK & !PRESENT) {
                pmm::free_frame(phys); // paylaşım kaydını geri al
                result = Err(error);
            }
        });
        if self.is_current() {
            crate::smp::tlb_shootdown(0); // ebeveynin değişen girişleri için TLB'yi boşalt
        }
        match result {
            Ok(()) => Ok(copy),
            Err(error) => {
                copy.destroy();
                Err(error)
            }
        }
    }

    /// Kullanıcı yarısındaki tüm sayfaları ve tabloları, sonra kökü serbest bırakır.
    /// Bu adres alanı aktifken çağrılmamalıdır.
    pub fn destroy(self) {
        assert!(!self.is_current(), "aktif adres alani yok edilemez");
        self.for_each_user_page(|_, phys, _| pmm::free_frame(phys));
        for i0 in 0..KERNEL_HALF_START {
            let e0 = unsafe { table(self.root).add(i0).read() };
            if e0 & PRESENT == 0 {
                continue;
            }
            for i1 in 0..ENTRIES {
                let e1 = unsafe { table(e0 & ADDRESS_MASK).add(i1).read() };
                if e1 & PRESENT == 0 || e1 & HUGE != 0 {
                    continue;
                }
                for i2 in 0..ENTRIES {
                    let e2 = unsafe { table(e1 & ADDRESS_MASK).add(i2).read() };
                    if e2 & PRESENT != 0 && e2 & HUGE == 0 {
                        pmm::free_frame(e2 & ADDRESS_MASK);
                    }
                }
                pmm::free_frame(e1 & ADDRESS_MASK);
            }
            pmm::free_frame(e0 & ADDRESS_MASK);
        }
        pmm::free_frame(self.root);
    }
}

/// Sayfanın TLB girdisini (bu çekirdekte) koşulsuz geçersiz kılar. `unmap` yalnızca o adres alanı etkinse yapar;
/// kernel yarısının eşlemesi kaldırılırken başka bir adres alanı etkin olabilir.
pub fn flush_page(virt: u64) {
    invalidate(virt);
}

/// Kernel adres alanında (açılış sayfa tabloları) eşleme. Heap gibi kernel yarısı haritaları için.
pub fn map(virt: u64, phys: u64, flags: u64) -> Result<(), MapError> {
    AddressSpace::kernel().map(virt, phys, flags)
}

pub fn unmap(virt: u64) -> Result<u64, MapError> {
    AddressSpace::kernel().unmap(virt)
}

pub fn translate(virt: u64) -> Option<u64> {
    AddressSpace::kernel().translate(virt)
}
