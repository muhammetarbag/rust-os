//! Eski (legacy) virtio-pci düzeninde sanal kuyruk: tanımlayıcı tablosu, kullanılabilir (avail) ve kullanılmış (used)
//! halkalar. virtio-blk (`blockdev.rs`) ve virtio-net (`virtio_net.rs`) bu ortak kodu kullanır.

use core::sync::atomic::{Ordering, fence};

use crate::port::{inw, outl, outw};
use crate::{boot, pmm};

// Eski virtio-pci G/Ç yazmaçları (BAR0); aygıt türüne özgü olanlar sürücülerde.
pub const REG_QUEUE_PFN: u16 = 0x08;
pub const REG_QUEUE_SIZE: u16 = 0x0C;
pub const REG_QUEUE_SELECT: u16 = 0x0E;
pub const REG_QUEUE_NOTIFY: u16 = 0x10;
pub const REG_STATUS: u16 = 0x12;
/// Okununca temizlenen kesme durum yazmacı (bit 0: kuyruk, bit 1: yapılandırma değişti).
pub const REG_ISR_STATUS: u16 = 0x13;

pub const STATUS_ACKNOWLEDGE: u8 = 1;
pub const STATUS_DRIVER: u8 = 2;
pub const STATUS_DRIVER_OK: u8 = 4;

/// Tanımlayıcı bayrakları
pub const DESC_NEXT: u16 = 1;
pub const DESC_WRITE: u16 = 2;

fn align_up(value: usize, align: usize) -> usize {
    (value + align - 1) & !(align - 1)
}

pub struct Queue {
    size: u16,
    descriptors: *mut u8,
    available: *mut u8,
    used: *mut u8,
    available_index: u16,
    last_used: u16,
}

impl Queue {
    /// `index` numaralı kuyruğu seçer, bitişik bellekte kurar ve aygıta bildirir. Kuyruk yoksa/bellek yoksa `None`.
    pub fn new(io_base: u16, index: u16) -> Option<Self> {
        unsafe {
            outw(io_base + REG_QUEUE_SELECT, index);
            let size = inw(io_base + REG_QUEUE_SIZE);
            if size == 0 {
                return None;
            }
            // Eski düzen: tanımlayıcı tablosu, ardından avail halkası; used halkası sonraki 4096 sınırında.
            let n = size as usize;
            let descriptors_bytes = 16 * n;
            let available_bytes = 6 + 2 * n;
            let used_offset = align_up(descriptors_bytes + available_bytes, 4096);
            let total = align_up(used_offset + 6 + 8 * n, 4096);
            let phys = pmm::alloc_contiguous(total / 4096)?;
            let virt = boot::phys_to_virt(phys);
            core::ptr::write_bytes(virt, 0, total);
            outl(io_base + REG_QUEUE_PFN, (phys >> 12) as u32);
            Some(Self {
                size,
                descriptors: virt,
                available: virt.add(descriptors_bytes),
                used: virt.add(used_offset),
                available_index: 0,
                last_used: 0,
            })
        }
    }

    /// Aygıta bu kuyruk için tamamlanma kesmesi göndermemesini söyler (`VIRTQ_AVAIL_F_NO_INTERRUPT`); yoklayarak
    /// bekleyen kuyruklar (disk, ağ gönderimi) için.
    pub fn suppress_interrupts(&self) {
        unsafe { (self.available as *mut u16).write_volatile(1) };
    }

    pub fn size(&self) -> u16 {
        self.size
    }

    /// `index`. tanımlayıcıyı yazar; zincirde devam varsa `flags`'a `DESC_NEXT` konup `next` verilir.
    pub unsafe fn set_descriptor(&self, index: u16, address: u64, length: u32, flags: u16, next: u16) {
        unsafe {
            let entry = self.descriptors.add(16 * index as usize);
            (entry as *mut u64).write_volatile(address);
            (entry.add(8) as *mut u32).write_volatile(length);
            (entry.add(12) as *mut u16).write_volatile(flags);
            (entry.add(14) as *mut u16).write_volatile(next);
        }
    }

    /// Zincirin başını kullanılabilir halkaya koyar.
    pub fn push(&mut self, head: u16) {
        unsafe {
            let slot = (self.available_index % self.size) as usize;
            (self.available.add(4 + 2 * slot) as *mut u16).write_volatile(head);
            fence(Ordering::SeqCst);
            self.available_index = self.available_index.wrapping_add(1);
            (self.available.add(2) as *mut u16).write_volatile(self.available_index);
            fence(Ordering::SeqCst);
        }
    }

    /// Tamamlanmış (henüz alınmamış) bir zincir var mı? Salt okunur; uyku koşullarında kullanılır.
    pub fn has_used(&self) -> bool {
        unsafe { (self.used.add(2) as *const u16).read_volatile() != self.last_used }
    }

    /// Aygıtın tamamladığı bir sonraki zinciri (baş tanımlayıcı, yazılan bayt) döndürür.
    pub fn pop_used(&mut self) -> Option<(u16, u32)> {
        unsafe {
            if (self.used.add(2) as *const u16).read_volatile() == self.last_used {
                return None;
            }
            fence(Ordering::SeqCst);
            let slot = (self.last_used % self.size) as usize;
            let entry = self.used.add(4 + 8 * slot);
            let id = (entry as *const u32).read_volatile() as u16;
            let length = (entry.add(4) as *const u32).read_volatile();
            self.last_used = self.last_used.wrapping_add(1);
            Some((id, length))
        }
    }
}
