use core::sync::atomic::{AtomicU64, Ordering};

use limine::memory_map::Entry;
use limine::request::{HhdmRequest, MemoryMapRequest, ModuleRequest, RequestsEndMarker, RequestsStartMarker, StackSizeRequest};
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

pub fn memory_map() -> &'static [&'static Entry] {
    MEMORY_MAP_REQUEST
        .get_response()
        .expect("Limine bellek haritasi cevabi yok")
        .entries()
}
