//! virtio-blk (eski/legacy PCI arayüzü) blok aygıtı sürücüsü. Kesme kullanmaz: istek gönderilir ve
//! tamamlanana kadar yoklanır. Her istek sektör (512 bayt) sınırında ve en çok bir sayfa büyüklüğündedir.

use core::sync::atomic::{AtomicU64, Ordering, fence};

use crate::port::{inb, inl, outb, outl, outw};
use crate::sync::SpinLock;
use crate::virtqueue::{DESC_NEXT, DESC_WRITE, Queue, REG_QUEUE_NOTIFY, REG_STATUS, STATUS_ACKNOWLEDGE, STATUS_DRIVER, STATUS_DRIVER_OK};
use crate::{boot, pci, pmm, println};

pub const SECTOR_SIZE: usize = 512;
const MAX_TRANSFER: usize = pmm::FRAME_SIZE as usize;

const VIRTIO_VENDOR: u16 = 0x1AF4;
const VIRTIO_BLOCK_LEGACY: u16 = 0x1001;

// Eski virtio-pci G/Ç yazmaçları (BAR0); kuyruk yazmaçları `virtqueue.rs`te.
const REG_GUEST_FEATURES: u16 = 0x04;
const REG_CONFIG_CAPACITY: u16 = 0x14;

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
    queue: Queue,
    /// İstek başlığı + durum baytı için fiziksel sayfa ve veri için "sıçrama" tamponu
    request_page: u64,
    data_page: u64,
}

/// Disk aygıtının kesme durum yazmacını okuyarak (temizler) olası bir INTx hattını bırakır. Ağ kartıyla aynı IRQ hattını
/// paylaşabilir; seviye tetiklemeli hat bırakılmazsa kesme sürekli yinelenirdi.
pub fn acknowledge_interrupt() {
    if let Some(device) = DEVICE.lock().as_ref() {
        unsafe { inb(device.io_base + crate::virtqueue::REG_ISR_STATUS) };
    }
}

/// Aygıta gönderilen okuma/yazma istekleri (blok önbelleğinin etkisini göstermek için).
static READ_REQUESTS: AtomicU64 = AtomicU64::new(0);
static WRITE_REQUESTS: AtomicU64 = AtomicU64::new(0);

/// (okuma isteği, yazma isteği) sayıları.
pub fn request_counts() -> (u64, u64) {
    (READ_REQUESTS.load(Ordering::Relaxed), WRITE_REQUESTS.load(Ordering::Relaxed))
}

pub fn reset_request_counts() {
    READ_REQUESTS.store(0, Ordering::Relaxed);
    WRITE_REQUESTS.store(0, Ordering::Relaxed);
}

unsafe impl Send for VirtioBlock {}

static DEVICE: SpinLock<Option<VirtioBlock>> = SpinLock::new(None);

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

        let Some(queue) = Queue::new(io_base, 0) else {
            println!("virtio-blk: kuyruk yok ya da bitisik bellek ayrilamadi");
            return false;
        };
        queue.suppress_interrupts(); // istekler yoklanarak beklenir; disk kesmesi gerekmez

        let (Some(request_page), Some(data_page)) = (pmm::alloc_frame(), pmm::alloc_frame()) else {
            println!("virtio-blk: DMA sayfalari ayrilamadi");
            return false;
        };

        outb(io_base + REG_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_DRIVER_OK);

        let capacity_low = inl(io_base + REG_CONFIG_CAPACITY) as u64;
        let capacity_high = inl(io_base + REG_CONFIG_CAPACITY + 4) as u64;
        let _ = inb(io_base + REG_STATUS);

        *DEVICE.lock() = Some(VirtioBlock {
            io_base,
            capacity_sectors: capacity_low | (capacity_high << 32),
            queue,
            request_page,
            data_page,
        });
    }
    true
}

impl VirtioBlock {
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
            self.queue.set_descriptor(0, self.request_page, 16, DESC_NEXT, 1);
            self.queue.set_descriptor(1, self.data_page, buffer.len() as u32, DESC_NEXT | if write { 0 } else { DESC_WRITE }, 2);
            self.queue.set_descriptor(2, self.request_page + status_offset as u64, 1, DESC_WRITE, 0);

            // Kullanılabilir halkaya zincirin başını (0) koy ve aygıta haber ver
            self.queue.push(0);
            outw(self.io_base + REG_QUEUE_NOTIFY, 0);
            if write {
                WRITE_REQUESTS.fetch_add(1, Ordering::Relaxed);
            } else {
                READ_REQUESTS.fetch_add(1, Ordering::Relaxed);
            }

            // Tamamlanma: used halkasına yeni giriş düşer
            let mut spins = 0;
            while self.queue.pop_used().is_none() {
                spins += 1;
                if spins > POLL_LIMIT {
                    return Err(BlockError::Timeout);
                }
                core::hint::spin_loop();
            }
            fence(Ordering::SeqCst);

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
