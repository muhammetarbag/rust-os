use core::alloc::{GlobalAlloc, Layout};
use core::mem::{align_of, size_of};
use core::ptr;

use crate::sync::SpinLock;
use crate::{pmm, vmm};

pub const HEAP_START: u64 = 0xffff_a000_0000_0000;
pub const HEAP_SIZE: u64 = 24 * 1024 * 1024;

/// Boş bir bloğun başına yazılan başlık. Bloklar adrese göre sıralı tutulur ve
/// serbest bırakılırken komşularıyla birleştirilir.
struct FreeBlock {
    size: usize,
    next: *mut FreeBlock,
}

const MIN_BLOCK_SIZE: usize = size_of::<FreeBlock>();
const BLOCK_ALIGN: usize = align_of::<FreeBlock>();

struct FreeList {
    head: FreeBlock,
}

unsafe impl Send for FreeList {}

fn align_up(value: usize, align: usize) -> usize {
    (value + align - 1) & !(align - 1)
}

/// Bir istek için gerçekten ayrılacak boyut ve hizalama.
fn adjust(layout: Layout) -> (usize, usize) {
    let size = align_up(layout.size().max(MIN_BLOCK_SIZE), BLOCK_ALIGN);
    let align = layout.align().max(BLOCK_ALIGN);
    (size, align)
}

impl FreeList {
    const fn new() -> Self {
        Self {
            head: FreeBlock {
                size: 0,
                next: ptr::null_mut(),
            },
        }
    }

    /// Boş bölgeyi adrese göre sıralı yerine ekler, öncesi/sonrasıyla bitişikse birleştirir.
    unsafe fn add_region(&mut self, addr: usize, size: usize) {
        debug_assert!(addr % BLOCK_ALIGN == 0 && size % BLOCK_ALIGN == 0 && size >= MIN_BLOCK_SIZE);
        unsafe {
            let mut prev: *mut FreeBlock = &raw mut self.head;
            while !(*prev).next.is_null() && ((*prev).next as usize) < addr {
                prev = (*prev).next;
            }
            let next = (*prev).next;

            let block = addr as *mut FreeBlock;
            block.write(FreeBlock { size, next });
            (*prev).next = block;

            if !next.is_null() && addr + (*block).size == next as usize {
                (*block).size += (*next).size;
                (*block).next = (*next).next;
            }
            let prev_end = prev as usize + (*prev).size;
            if prev != &raw mut self.head && prev_end == addr {
                (*prev).size += (*block).size;
                (*prev).next = (*block).next;
            }
        }
    }

    unsafe fn alloc(&mut self, layout: Layout) -> *mut u8 {
        let (size, align) = adjust(layout);
        unsafe {
            let mut prev: *mut FreeBlock = &raw mut self.head;
            while !(*prev).next.is_null() {
                let block = (*prev).next;
                let start = block as usize;
                let end = start + (*block).size;
                let mut alloc_start = align_up(start, align);
                // Öndeki artık ya hiç olmalı ya da bir `FreeBlock` başlığı sığacak kadar büyük olmalı.
                if alloc_start != start && alloc_start - start < MIN_BLOCK_SIZE {
                    alloc_start = align_up(start + MIN_BLOCK_SIZE, align);
                }
                if let Some(alloc_end) = alloc_start.checked_add(size) {
                    let front = alloc_start - start;
                    let back = end.wrapping_sub(alloc_end);
                    if alloc_end <= end && (front == 0 || front >= MIN_BLOCK_SIZE) && (back == 0 || back >= MIN_BLOCK_SIZE) {
                        (*prev).next = (*block).next;
                        if front > 0 {
                            self.add_region(start, front);
                        }
                        if back > 0 {
                            self.add_region(alloc_end, back);
                        }
                        return alloc_start as *mut u8;
                    }
                }
                prev = block;
            }
        }
        ptr::null_mut()
    }

    unsafe fn dealloc(&mut self, ptr: *mut u8, layout: Layout) {
        let (size, _) = adjust(layout);
        unsafe { self.add_region(ptr as usize, size) };
    }

    fn free_bytes(&self) -> usize {
        let mut total = 0;
        let mut block = self.head.next;
        while !block.is_null() {
            unsafe {
                total += (*block).size;
                block = (*block).next;
            }
        }
        total
    }

    fn free_blocks(&self) -> usize {
        let mut count = 0;
        let mut block = self.head.next;
        while !block.is_null() {
            count += 1;
            block = unsafe { (*block).next };
        }
        count
    }
}

struct KernelHeap(SpinLock<FreeList>);

unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { self.0.lock().alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { self.0.lock().dealloc(ptr, layout) };
    }
}

#[global_allocator]
static HEAP: KernelHeap = KernelHeap(SpinLock::new(FreeList::new()));

/// Heap bölgesindeki sayfaları PMM'den aldığı çerçevelerle eşler ve allocator'a verir.
pub fn init() {
    let mut offset = 0;
    while offset < HEAP_SIZE {
        let frame = pmm::alloc_frame().expect("heap icin frame kalmadi");
        vmm::map(HEAP_START + offset, frame, vmm::WRITABLE | vmm::NO_EXECUTE).expect("heap eslemesi basarisiz");
        offset += pmm::FRAME_SIZE;
    }
    unsafe { HEAP.0.lock().add_region(HEAP_START as usize, HEAP_SIZE as usize) };
}

pub fn free_bytes() -> usize {
    HEAP.0.lock().free_bytes()
}

pub fn free_blocks() -> usize {
    HEAP.0.lock().free_blocks()
}
