//! virtio-net (eski/legacy PCI arayüzü) ağ kartı sürücüsü. Alım kesmeyle uyandırılır: kart bir paket alınca PCI INTx hattı
//! (PIC IRQ'su) tetiklenir, işleyici ağ iş parçacığını (`netd`) uyandırır, o da `poll` ile tamponları toplar. Kesme
//! gelmezse (IRQ atanmamış ya da kapatılmış) `netd` her zamanlayıcı vuruşunda yoklamaya devam eder. Gönderim eş zamanlıdır
//! (aygıt alana kadar yoklanır).

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU8, AtomicU16, AtomicU64, Ordering};

use crate::port::{inb, inl, outb, outl, outw};
use crate::sync::SpinLock;
use crate::virtqueue::{DESC_WRITE, Queue, REG_ISR_STATUS, REG_QUEUE_NOTIFY, REG_STATUS, STATUS_ACKNOWLEDGE, STATUS_DRIVER, STATUS_DRIVER_OK};
use crate::{boot, pci, pic, pmm, println};

const VIRTIO_VENDOR: u16 = 0x1AF4;
const VIRTIO_NET_LEGACY: u16 = 0x1000;

const REG_HOST_FEATURES: u16 = 0x00;
const REG_GUEST_FEATURES: u16 = 0x04;
const REG_CONFIG_MAC: u16 = 0x14;

const FEATURE_MAC: u32 = 1 << 5;

/// Her paketin başındaki virtio-net başlığı (özellik olmadan 10 bayt).
const HEADER_SIZE: usize = 10;
const RX_BUFFERS: usize = 32;
const RX_BUFFER_BYTES: u32 = 2048;
pub const MAX_FRAME: usize = 1514;
const POLL_LIMIT: u64 = 20_000_000;

/// Kesme için: G/Ç tabanı (kilitsiz erişim; işleyici `NIC` kilidini almaz), PIC IRQ numarası (0 = yok), kesme sayısı.
static IO_BASE: AtomicU16 = AtomicU16::new(0);
static IRQ_LINE: AtomicU8 = AtomicU8::new(0);
static INTERRUPTS: AtomicU64 = AtomicU64::new(0);

/// Kartın bağlı olduğu PIC IRQ numarası (kesme kullanılabiliyorsa).
pub fn irq_line() -> Option<u8> {
    match IRQ_LINE.load(Ordering::Relaxed) {
        0 => None,
        line => Some(line),
    }
}

/// IRQ'nun IDT vektörü.
pub fn irq_vector() -> Option<u8> {
    irq_line().map(|line| line + crate::idt::IRQ_BASE)
}

/// Kesmeyi PIC'te açar/kapatır; kesme hattı yoksa `false`.
pub fn set_interrupts_enabled(enabled: bool) -> bool {
    let Some(line) = irq_line() else {
        return false;
    };
    if enabled {
        pic::unmask(line);
    } else {
        pic::mask(line);
    }
    true
}

pub fn interrupt_count() -> u64 {
    INTERRUPTS.load(Ordering::Relaxed)
}

/// IRQ işleyicisi: kartın kesme durum yazmacını okuyarak hattı bırakır, ağ iş parçacığını uyandırır.
pub fn handle_interrupt() {
    let base = IO_BASE.load(Ordering::Relaxed);
    if base != 0 {
        unsafe { inb(base + REG_ISR_STATUS) };
    }
    crate::blockdev::handle_interrupt(); // hattı paylaşan disk de bırakılsın (ve bekleyeni uyandırılsın)
    INTERRUPTS.fetch_add(1, Ordering::Relaxed);
    crate::net::on_interrupt();
}

struct Nic {
    io_base: u16,
    mac: [u8; 6],
    rx: Queue,
    tx: Queue,
    rx_pages: Vec<u64>,
    tx_page: u64,
}

unsafe impl Send for Nic {}

static NIC: SpinLock<Option<Nic>> = SpinLock::new(None);

/// Ağ kartını bulur ve başlatır; MAC adresini döndürür (kart yoksa `None`).
pub fn init() -> Option<[u8; 6]> {
    let device = pci::find(VIRTIO_VENDOR, VIRTIO_NET_LEGACY)?;
    device.enable_io_and_bus_master();
    let bar0 = device.bar(0);
    if bar0 & 1 == 0 {
        println!("virtio-net: BAR0 G/C alani degil");
        return None;
    }
    let io_base = (bar0 & !0b11) as u16;

    unsafe {
        outb(io_base + REG_STATUS, 0);
        outb(io_base + REG_STATUS, STATUS_ACKNOWLEDGE);
        outb(io_base + REG_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER);
        let host_features = inl(io_base + REG_HOST_FEATURES);
        if host_features & FEATURE_MAC == 0 {
            println!("virtio-net: aygit MAC ozelligi sunmuyor");
            return None;
        }
        outl(io_base + REG_GUEST_FEATURES, FEATURE_MAC);

        let rx = Queue::new(io_base, 0)?;
        let tx = Queue::new(io_base, 1)?;
        tx.suppress_interrupts(); // gönderim yoklanarak beklenir

        let mut rx_pages = Vec::new();
        let mut nic_rx = rx;
        for index in 0..RX_BUFFERS.min(nic_rx.size() as usize) {
            let page = pmm::alloc_frame()?;
            rx_pages.push(page);
            nic_rx.set_descriptor(index as u16, page, RX_BUFFER_BYTES, DESC_WRITE, 0);
            nic_rx.push(index as u16);
        }
        let tx_page = pmm::alloc_frame()?;

        let mut mac = [0u8; 6];
        for (offset, byte) in mac.iter_mut().enumerate() {
            *byte = inb(io_base + REG_CONFIG_MAC + offset as u16);
        }

        outb(io_base + REG_STATUS, STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_DRIVER_OK);
        outw(io_base + REG_QUEUE_NOTIFY, 0); // alım tamponları hazır
        *NIC.lock() = Some(Nic {
            io_base,
            mac,
            rx: nic_rx,
            tx,
            rx_pages,
            tx_page,
        });
        IO_BASE.store(io_base, Ordering::Relaxed);
        let line = device.interrupt_line();
        if (1..=15).contains(&line) {
            IRQ_LINE.store(line, Ordering::Relaxed);
            pic::unmask(line);
        }
        Some(mac)
    }
}

/// Bir Ethernet çerçevesi gönderir ve aygıtın aldığını bekler.
pub fn send(frame: &[u8]) -> Result<(), ()> {
    if frame.is_empty() || frame.len() > MAX_FRAME {
        return Err(());
    }
    let mut guard = NIC.lock();
    let nic = guard.as_mut().ok_or(())?;
    unsafe {
        let page = boot::phys_to_virt(nic.tx_page);
        core::ptr::write_bytes(page, 0, HEADER_SIZE); // sağlama toplamı/bölümleme istemiyoruz
        core::ptr::copy_nonoverlapping(frame.as_ptr(), page.add(HEADER_SIZE), frame.len());
        nic.tx.set_descriptor(0, nic.tx_page, (HEADER_SIZE + frame.len()) as u32, 0, 0);
        nic.tx.push(0);
        outw(nic.io_base + REG_QUEUE_NOTIFY, 1);
        let mut spins = 0;
        loop {
            if nic.tx.pop_used().is_some() {
                return Ok(());
            }
            spins += 1;
            if spins > POLL_LIMIT {
                return Err(());
            }
            core::hint::spin_loop();
        }
    }
}

/// Gelmiş tüm çerçeveleri toplar ve alım tamponlarını aygıta geri verir.
pub fn poll() -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    let mut guard = NIC.lock();
    let Some(nic) = guard.as_mut() else {
        return frames;
    };
    let mut reposted = false;
    while let Some((id, length)) = nic.rx.pop_used() {
        let page = boot::phys_to_virt(nic.rx_pages[id as usize]);
        let length = length as usize;
        if length > HEADER_SIZE && length <= RX_BUFFER_BYTES as usize {
            frames.push(unsafe { core::slice::from_raw_parts(page.add(HEADER_SIZE), length - HEADER_SIZE) }.to_vec());
        }
        nic.rx.push(id);
        reposted = true;
    }
    if reposted {
        unsafe { outw(nic.io_base + REG_QUEUE_NOTIFY, 0) };
    }
    frames
}

pub fn mac() -> Option<[u8; 6]> {
    NIC.lock().as_ref().map(|nic| nic.mac)
}
