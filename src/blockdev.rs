//! virtio-blk (eski/legacy PCI arayüzü) blok aygıtı sürücüsü. Kesme kullanmaz: istek gönderilir ve
//! tamamlanana kadar yoklanır. Her istek sektör (512 bayt) sınırında ve en çok bir sayfa büyüklüğündedir.

use core::sync::atomic::{Ordering, fence};

use crate::sync::SpinLock;
use crate::{boot, pci, pmm, println};
use crate::port::{inb, inl, inw, outb, outl, outw};

pub const SECTOR_SIZE: usize = 512;
const MAX_TRANSFER: usize = pmm::FRAME_SIZE as usize;

const VIRTIO_VENDOR: u16 = 0x1AF4;
const VIRTIO_BLOCK_LEGACY: u16 = 0x1001;

// Eski virtio-pci G/Ç yazmaçları (BAR0)
const REG_GUEST_FEATURES: u16 = 0x04;
const REG_QUEUE_PFN: u16 = 0x08;
const REG_QUEUE_SIZE: u16 = 0x0C;
const REG_QUEUE_SELECT: u16 = 0x0E;
const REG_QUEUE_NOTIFY: u16 = 0x10;
const REG_STATUS: u16 = 0x12;
const REG_CONFIG_CAPACITY: u16 = 0x14;

const STATUS_ACKNOWLEDGE: u8 = 1;
const STATUS_DRIVER: u8 = 2;
const STATUS_DRIVER_OK: u8 = 4;

const DESC_NEXT: u16 = 1;
const DESC_WRITE: u16 = 2;
const REQUEST_READ: u32 = 0;
const REQUEST_WRITE: u32 = 1;
const POLL_LIMIT: u64 = 50_000_000;

#[derive(Debug, PartialEq, Eq)]
pub enum BlockError {
    NoDevice,
    OutOfRange,
    BadLength,
    Io,
    Timeout,
}

struct VirtioBlock {
    io_base: u16,
    capacity_sectors: u64,
    queue_size: u16,
    /// Kuyruk bölgelerinin sanal adresleri (HHDM üzerinden)
    descriptors: *mut u8,
    available: *mut u8,
    used: *mut u8,
    /// İstek başlığı + durum baytı için fiziksel sayfa ve veri için "sıçrama" tamponu
    request_page: u64,
    data_page: u64,
    next_available: u16,
    last_used: u16,
}

unsafe impl Send for VirtioBlock {}

static DEVICE: SpinLock<Option<VirtioBlock>> = SpinLock::new(None);

fn align_up(value: usize, align: usize) -> usize {
    (value + align - 1) & !(align - 1)
}

/// Aygıtı bulup başlatır. Aygıt yoksa `false` döner (disk isteğe bağlıdır).
pub fn init() -> bool {
    let Some(device) = pci::find(VIRTIO_VENDOR, VIRTIO_BLOCK_LEGACY) else {
        return false;
    };
    device.enable_io_and_bus_master();
    let bar0 = device.bar(0);
    if bar0 & 1 == 0 {
        println!("virtio-blk: BAR0 G/C alani degil, desteklenmiyor");
        return false;
    }
    let io_base = (bar0 & !0b11) as u16;

    unsafe {
        outb(io_base + REG_STATUS, 0); // sıfırla
        outb(io_base + REG_STATUS, STATUS_ACKNOWLEDGE);
        outb(io_base + REG_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER);
        outl(io_base + REG_GUEST_FEATURES, 0); // hiçbir özellik istemiyoruz (düz, dolaylı olmayan tanımlayıcılar)

        outw(io_base + REG_QUEUE_SELECT, 0);
        let queue_size = inw(io_base + REG_QUEUE_SIZE);
        if queue_size == 0 {
            println!("virtio-blk: kuyruk yok");
            return false;
        }

        // Eski düzen: tanımlayıcı tablosu, ardından avail halkası; used halkası sonraki 4096 sınırında.
        let n = queue_size as usize;
        let descriptors_bytes = 16 * n;
        let available_bytes = 6 + 2 * n;
        let used_offset = align_up(descriptors_bytes + available_bytes, 4096);
        let used_bytes = 6 + 8 * n;
        let total = align_up(used_offset + used_bytes, 4096);

        let Some(queue_phys) = pmm::alloc_contiguous(total / 4096) else {
            println!("virtio-blk: kuyruk icin bitisik bellek yok");
            return false;
        };
        let queue_virt = boot::phys_to_virt(queue_phys);
        core::ptr::write_bytes(queue_virt, 0, total);

        let (Some(request_page), Some(data_page)) = (pmm::alloc_frame(), pmm::alloc_frame()) else {
            println!("virtio-blk: DMA sayfalari ayrilamadi");
            return false;
        };

        outl(io_base + REG_QUEUE_PFN, (queue_phys >> 12) as u32);
        outb(io_base + REG_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_DRIVER_OK);

        let capacity_low = inl(io_base + REG_CONFIG_CAPACITY) as u64;
        let capacity_high = inl(io_base + REG_CONFIG_CAPACITY + 4) as u64;
        let _ = inb(io_base + REG_STATUS);

        *DEVICE.lock() = Some(VirtioBlock {
            io_base,
            capacity_sectors: capacity_low | (capacity_high << 32),
            queue_size,
            descriptors: queue_virt,
            available: queue_virt.add(descriptors_bytes),
            used: queue_virt.add(used_offset),
            request_page,
            data_page,
            next_available: 0,
            last_used: 0,
        });
    }
    true
}

impl VirtioBlock {
    unsafe fn write_descriptor(&self, index: u16, address: u64, length: u32, flags: u16, next: u16) {
        unsafe {
            let entry = self.descriptors.add(16 * index as usize);
            (entry as *mut u64).write_volatile(address);
            (entry.add(8) as *mut u32).write_volatile(length);
            (entry.add(12) as *mut u16).write_volatile(flags);
            (entry.add(14) as *mut u16).write_volatile(next);
        }
    }

    /// Tek bir okuma/yazma isteğini gönderir ve tamamlanmasını bekler. `buffer` en çok bir sayfadır.
    fn transfer(&mut self, write: bool, sector: u64, buffer: &mut [u8]) -> Result<(), BlockError> {
        if buffer.is_empty() || buffer.len() % SECTOR_SIZE != 0 || buffer.len() > MAX_TRANSFER {
            return Err(BlockError::BadLength);
        }
        let sectors = (buffer.len() / SECTOR_SIZE) as u64;
        if sector.checked_add(sectors).is_none_or(|end| end > self.capacity_sectors) {
            return Err(BlockError::OutOfRange);
        }

        let header = boot::phys_to_virt(self.request_page);
        let data = boot::phys_to_virt(self.data_page);
        let status_offset = 16;
        unsafe {
            (header as *mut u32).write_volatile(if write { REQUEST_WRITE } else { REQUEST_READ });
            (header.add(4) as *mut u32).write_volatile(0);
            (header.add(8) as *mut u64).write_volatile(sector);
            header.add(status_offset).write_volatile(0xFF);
            if write {
                core::ptr::copy_nonoverlapping(buffer.as_ptr(), data, buffer.len());
            }

            // Üç parçalı zincir: başlık (aygıt okur), veri (okumada aygıt yazar), durum baytı (aygıt yazar)
            self.write_descriptor(0, self.request_page, 16, DESC_NEXT, 1);
            self.write_descriptor(1, self.data_page, buffer.len() as u32, DESC_NEXT | if write { 0 } else { DESC_WRITE }, 2);
            self.write_descriptor(2, self.request_page + status_offset as u64, 1, DESC_WRITE, 0);

            // Kullanılabilir halkaya zincirin başını (0) koy ve indeksi ilerlet
            let slot = (self.next_available % self.queue_size) as usize;
            (self.available.add(4 + 2 * slot) as *mut u16).write_volatile(0);
            fence(Ordering::SeqCst);
            self.next_available = self.next_available.wrapping_add(1);
            (self.available.add(2) as *mut u16).write_volatile(self.next_available);
            fence(Ordering::SeqCst);
            outw(self.io_base + REG_QUEUE_NOTIFY, 0);

            // Tamamlanma: used.idx ilerler
            let mut spins = 0;
            while (self.used.add(2) as *const u16).read_volatile() == self.last_used {
                spins += 1;
                if spins > POLL_LIMIT {
                    return Err(BlockError::Timeout);
                }
                core::hint::spin_loop();
            }
            fence(Ordering::SeqCst);
            self.last_used = self.last_used.wrapping_add(1);

            if header.add(status_offset).read_volatile() != 0 {
                return Err(BlockError::Io);
            }
            if !write {
                core::ptr::copy_nonoverlapping(data, buffer.as_mut_ptr(), buffer.len());
            }
        }
        Ok(())
    }
}

pub fn read(sector: u64, buffer: &mut [u8]) -> Result<(), BlockError> {
    DEVICE.lock().as_mut().ok_or(BlockError::NoDevice)?.transfer(false, sector, buffer)
}

pub fn write(sector: u64, buffer: &[u8]) -> Result<(), BlockError> {
    let mut copy = alloc::vec::Vec::from(buffer);
    DEVICE.lock().as_mut().ok_or(BlockError::NoDevice)?.transfer(true, sector, &mut copy)
}

pub fn capacity_sectors() -> Option<u64> {
    DEVICE.lock().as_ref().map(|device| device.capacity_sectors)
}
