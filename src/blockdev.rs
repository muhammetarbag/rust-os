//! virtio-blk (eski/legacy PCI arayüzü) blok aygıtı sürücüsü. İstek gönderilir; tamamlanma KESMEYLE bildirilir ve
//! bekleyen görev uyur (bu sırada CPU başka görevlere gider). Kesme kaçsa da en çok bir vuruş (10 ms) sonra yoklamayla yakalanır;
//! kesmelerin kapalı olduğu erken açılışta ya da kesme bağlamında doğrudan yoklanır. Aygıt `Mutex` ile korunur (uyuyabilir),
//! tek istek uçuşta. Her istek sektör (512 bayt) sınırında ve en çok bir sayfa büyüklüğündedir.

use core::sync::atomic::{AtomicU16, AtomicU8, AtomicU64, Ordering, fence};

use crate::port::{inb, inl, outb, outl, outw};
use crate::sync::Mutex;
use crate::virtqueue::{DESC_NEXT, DESC_WRITE, Queue, REG_QUEUE_NOTIFY, REG_STATUS, STATUS_ACKNOWLEDGE, STATUS_DRIVER, STATUS_DRIVER_OK};
use crate::{boot, cpu, pci, pic, pit, pmm, println, scheduler};

pub const SECTOR_SIZE: usize = 512;
const MAX_TRANSFER: usize = pmm::FRAME_SIZE as usize;
/// Bir istekte aktarılabilecek en çok bayt (birleştirme için).
pub const MAX_TRANSFER_BYTES: usize = MAX_TRANSFER;

const VIRTIO_VENDOR: u16 = 0x1AF4;
const VIRTIO_BLOCK_LEGACY: u16 = 0x1001;

// Eski virtio-pci G/Ç yazmaçları (BAR0); kuyruk yazmaçları `virtqueue.rs`te.
const REG_GUEST_FEATURES: u16 = 0x04;
const REG_CONFIG_CAPACITY: u16 = 0x14;

const REQUEST_READ: u32 = 0;
const REQUEST_WRITE: u32 = 1;
const POLL_LIMIT: u64 = 50_000_000;
/// Uykuda beklerken zaman aşımı (vuruş): 30 sn.
const TIMEOUT_TICKS: u64 = 3000;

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

/// Kesme için (işleyici `DEVICE` kilidini almaz): G/Ç tabanı, PIC IRQ numarası (0 = yok), kesme sayısı, uyuyan istekçi.
static IO_BASE: AtomicU16 = AtomicU16::new(0);
static IRQ_LINE: AtomicU8 = AtomicU8::new(0);
static INTERRUPTS: AtomicU64 = AtomicU64::new(0);
static WAITER: AtomicU64 = AtomicU64::new(0);
/// Test düğmesi: doğruysa kesmeler açık olsa bile tamamlanma meşgul bekleyerek (yoklayarak) beklenir (`diskstat poll`).
static FORCE_POLLING: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn set_force_polling(enabled: bool) {
    FORCE_POLLING.store(enabled, Ordering::Relaxed);
}

/// Diskin bağlı olduğu PIC IRQ numarası (kesme kullanılabiliyorsa).
pub fn irq_line() -> Option<u8> {
    match IRQ_LINE.load(Ordering::Relaxed) {
        0 => None,
        line => Some(line),
    }
}

pub fn irq_vector() -> Option<u8> {
    irq_line().map(|line| line + crate::idt::IRQ_BASE)
}

pub fn interrupt_count() -> u64 {
    INTERRUPTS.load(Ordering::Relaxed)
}

/// IRQ işleyicisi: aygıtın kesme durum yazmacını okuyarak (temizler) hattı bırakır ve uyuyan istekçiyi uyandırır. Ağ kartıyla aynı
/// hattı paylaşabilir (o işleyici de bunu çağırır); seviye tetiklemeli hat bırakılmazsa kesme sürekli yinelenirdi.
pub fn handle_interrupt() {
    let base = IO_BASE.load(Ordering::Relaxed);
    if base == 0 {
        return;
    }
    let status = unsafe { inb(base + crate::virtqueue::REG_ISR_STATUS) };
    if status & 1 != 0 {
        INTERRUPTS.fetch_add(1, Ordering::Relaxed);
        let waiter = WAITER.load(Ordering::Acquire);
        if waiter != 0 {
            scheduler::wake_sleeping(waiter);
        }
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

static DEVICE: Mutex<Option<VirtioBlock>> = Mutex::new(None);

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

        let (Some(request_page), Some(data_page)) = (pmm::alloc_frame(), pmm::alloc_frame()) else {
            println!("virtio-blk: DMA sayfalari ayrilamadi");
            return false;
        };

        outb(io_base + REG_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_DRIVER_OK);

        let capacity_low = inl(io_base + REG_CONFIG_CAPACITY) as u64;
        let capacity_high = inl(io_base + REG_CONFIG_CAPACITY + 4) as u64;
        let _ = inb(io_base + REG_STATUS);

        let line = device.interrupt_line();
        IO_BASE.store(io_base, Ordering::Relaxed);
        if (1..16).contains(&line) {
            IRQ_LINE.store(line, Ordering::Relaxed);
            pic::unmask(line);
        }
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
    /// Kesmeler açıkken uyur (CPU başka göreve gider; kesme ya da en geç bir vuruş sonra yoklama uyandırır); kapalıyken yoklar.
    fn wait_for_completion(&mut self) -> Result<(), BlockError> {
        let started = pit::ticks();
        let mut spins = 0u64;
        loop {
            if self.queue.pop_used().is_some() {
                return Ok(());
            }
            if cpu::interrupts_enabled() && !FORCE_POLLING.load(Ordering::Relaxed) {
                if pit::ticks().wrapping_sub(started) > TIMEOUT_TICKS {
                    return Err(BlockError::Timeout);
                }
                let queue = &self.queue;
                scheduler::sleep_unless(1, || queue.has_used());
            } else {
                spins += 1;
                if spins > POLL_LIMIT {
                    return Err(BlockError::Timeout);
                }
                core::hint::spin_loop();
            }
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
            self.queue.set_descriptor(0, self.request_page, 16, DESC_NEXT, 1);
            self.queue.set_descriptor(1, self.data_page, buffer.len() as u32, DESC_NEXT | if write { 0 } else { DESC_WRITE }, 2);
            self.queue.set_descriptor(2, self.request_page + status_offset as u64, 1, DESC_WRITE, 0);

            // Kullanılabilir halkaya zincirin başını (0) koy ve aygıta haber ver
            WAITER.store(scheduler::current_id(), Ordering::Release);
            self.queue.push(0);
            outw(self.io_base + REG_QUEUE_NOTIFY, 0);
            if write {
                WRITE_REQUESTS.fetch_add(1, Ordering::Relaxed);
            } else {
                READ_REQUESTS.fetch_add(1, Ordering::Relaxed);
            }

            // Tamamlanma: used halkasına yeni giriş düşer
            self.wait_for_completion()?;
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
