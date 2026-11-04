use core::sync::atomic::{AtomicU64, Ordering};

use limine::memory_map::Entry;
use limine::request::{FramebufferRequest, HhdmRequest, MemoryMapRequest, ModuleRequest, MpRequest, RequestsEndMarker, RequestsStartMarker, StackSizeRequest};
use limine::BaseRevision;

const KERNEL_STACK_SIZE: u64 = 256 * 1024;

#[used]
#[unsafe(link_section = ".limine_requests_start")]
static REQUESTS_START: RequestsStartMarker = RequestsStartMarker::new();

#[used]
#[unsafe(link_section = ".limine_requests")]
static BASE_REVISION: BaseRevision = BaseRevision::new();

#[used]
#[unsafe(link_section = ".limine_requests")]
static STACK_SIZE_REQUEST: StackSizeRequest = StackSizeRequest::new().with_size(KERNEL_STACK_SIZE);

#[used]
#[unsafe(link_section = ".limine_requests")]
static HHDM_REQUEST: HhdmRequest = HhdmRequest::new();

#[used]
#[unsafe(link_section = ".limine_requests")]
static MEMORY_MAP_REQUEST: MemoryMapRequest = MemoryMapRequest::new();

#[used]
#[unsafe(link_section = ".limine_requests")]
static MODULE_REQUEST: ModuleRequest = ModuleRequest::new();

#[used]
#[unsafe(link_section = ".limine_requests")]
static FRAMEBUFFER_REQUEST: FramebufferRequest = FramebufferRequest::new();

#[used]
#[unsafe(link_section = ".limine_requests")]
static MP_REQUEST: MpRequest = MpRequest::new();

#[used]
#[unsafe(link_section = ".limine_requests_end")]
static REQUESTS_END: RequestsEndMarker = RequestsEndMarker::new();

static HHDM_OFFSET: AtomicU64 = AtomicU64::new(0);

pub fn init() {
    assert!(BASE_REVISION.is_supported(), "Limine base revision desteklenmiyor");
    let hhdm = HHDM_REQUEST.get_response().expect("Limine HHDM cevabi yok");
    HHDM_OFFSET.store(hhdm.offset(), Ordering::Relaxed);
}

pub fn hhdm_offset() -> u64 {
    HHDM_OFFSET.load(Ordering::Relaxed)
}

/// Fiziksel adresi, Limine'in kurduğu doğrudan eşlemede (HHDM) karşılık gelen sanal adrese çevirir.
pub fn phys_to_virt(phys: u64) -> *mut u8 {
    (phys + hhdm_offset()) as *mut u8
}

/// Limine'in bellek içine yüklediği `initrd.tar` modülü (yoksa `None`).
pub fn initrd() -> Option<&'static [u8]> {
    let response = MODULE_REQUEST.get_response()?;
    let file = response.modules().iter().find(|file| file.path().to_bytes().ends_with(b"initrd.tar"))?;
    Some(unsafe { core::slice::from_raw_parts(file.addr(), file.size() as usize) })
}

/// Limine'in ayarladığı ilk grafik çerçeve tamponu (varsa).
pub struct FramebufferInfo {
    pub address: *mut u8,
    pub width: usize,
    pub height: usize,
    pub pitch: usize,
    pub bits_per_pixel: u16,
    pub red_shift: u8,
    pub green_shift: u8,
    pub blue_shift: u8,
}

pub fn framebuffer() -> Option<FramebufferInfo> {
    let response = FRAMEBUFFER_REQUEST.get_response()?;
    let framebuffer = response.framebuffers().next()?;
    Some(FramebufferInfo {
        address: framebuffer.addr(),
        width: framebuffer.width() as usize,
        height: framebuffer.height() as usize,
        pitch: framebuffer.pitch() as usize,
        bits_per_pixel: framebuffer.bpp(),
        red_shift: framebuffer.red_mask_shift(),
        green_shift: framebuffer.green_mask_shift(),
        blue_shift: framebuffer.blue_mask_shift(),
    })
}

pub fn memory_map() -> &'static [&'static Entry] {
    MEMORY_MAP_REQUEST
        .get_response()
        .expect("Limine bellek haritasi cevabi yok")
        .entries()
}

/// Limine'in çok çekirdek bilgisi (yoksa tek çekirdek).
pub fn mp_response() -> Option<&'static limine::response::MpResponse> {
    MP_REQUEST.get_response()
}
