use limine::memory_map::EntryType;

use crate::boot;
use crate::sync::SpinLock;

pub const FRAME_SIZE: u64 = 4096;
const MIN_BITMAP_ADDRESS: u64 = 0x10_0000;

/// Her bit bir 4 KiB'lık fiziksel çerçeveyi (frame) temsil eder: 1 = kullanımda, 0 = boş.
/// `shares`, çerçeve başına "ilk sahibin ötesindeki ek sahip" sayısıdır (copy-on-write `fork` için):
/// 0 = tek sahip. `free_frame` ek sahip varsa yalnızca sayacı azaltır, çerçeve son sahibi bırakınca boşalır.
struct FrameAllocator {
    bitmap: *mut u64,
    shares: *mut u16,
    words: usize,
    frames: usize,
    free: usize,
    hint: usize,
}

unsafe impl Send for FrameAllocator {}

static PMM: SpinLock<FrameAllocator> = SpinLock::new(FrameAllocator {
    bitmap: core::ptr::null_mut(),
    shares: core::ptr::null_mut(),
    words: 0,
    frames: 0,
    free: 0,
    hint: 0,
});

impl FrameAllocator {
    fn set_used(&mut self, frame: usize) {
        unsafe { *self.bitmap.add(frame / 64) |= 1 << (frame % 64) };
    }

    fn set_free(&mut self, frame: usize) {
        unsafe { *self.bitmap.add(frame / 64) &= !(1 << (frame % 64)) };
    }

    fn is_used(&self, frame: usize) -> bool {
        unsafe { *self.bitmap.add(frame / 64) & (1 << (frame % 64)) != 0 }
    }

    fn alloc(&mut self) -> Option<u64> {
        if self.free == 0 {
            return None;
        }
        let start_word = self.hint / 64;
        for i in 0..self.words {
            let word_index = (start_word + i) % self.words;
            let word = unsafe { *self.bitmap.add(word_index) };
            if word != u64::MAX {
                let frame = word_index * 64 + (!word).trailing_zeros() as usize;
                self.set_used(frame);
                self.free -= 1;
                self.hint = frame;
                return Some(frame as u64 * FRAME_SIZE);
            }
        }
        None
    }

    /// Fiziksel olarak ardışık `count` boş çerçeve arar (DMA tamponları için).
    fn alloc_contiguous(&mut self, count: usize) -> Option<u64> {
        let mut run = 0;
        for frame in 0..self.frames {
            if self.is_used(frame) {
                run = 0;
                continue;
            }
            run += 1;
            if run == count {
                let first = frame + 1 - count;
                for used in first..=frame {
                    self.set_used(used);
                }
                self.free -= count;
                return Some(first as u64 * FRAME_SIZE);
            }
        }
        None
    }

    fn free_frame(&mut self, phys: u64) {
        assert!(phys % FRAME_SIZE == 0, "hizasiz frame adresi {:#x}", phys);
        let frame = (phys / FRAME_SIZE) as usize;
        assert!(frame < self.frames, "gecersiz frame {:#x}", phys);
        assert!(self.is_used(frame), "frame iki kez serbest birakildi: {:#x}", phys);
        let extra = unsafe { self.shares.add(frame) };
        if unsafe { *extra } > 0 {
            unsafe { *extra -= 1 };
            return;
        }
        self.set_free(frame);
        self.free += 1;
        self.hint = frame;
    }

    fn share(&mut self, phys: u64) {
        let frame = (phys / FRAME_SIZE) as usize;
        assert!(frame < self.frames && self.is_used(frame), "kullanimda olmayan frame paylasilamaz: {:#x}", phys);
        let extra = unsafe { self.shares.add(frame) };
        assert!(unsafe { *extra } < u16::MAX, "frame paylasim sayaci tasti: {:#x}", phys);
        unsafe { *extra += 1 };
    }

    fn is_shared(&self, phys: u64) -> bool {
        unsafe { *self.shares.add((phys / FRAME_SIZE) as usize) > 0 }
    }
}

/// Bellek haritasındaki USABLE bölgelerden bit eşlemi kurar. Eşlemin kendisi de
/// ilk yeterince büyük USABLE bölgenin başına konur ve kullanımda işaretlenir.
pub fn init() {
    let entries = boot::memory_map();
    let usable = |entry: &limine::memory_map::Entry| entry.entry_type == EntryType::USABLE;

    let max_end = entries
        .iter()
        .filter(|entry| usable(entry))
        .map(|entry| entry.base + entry.length)
        .max()
        .expect("kullanilabilir bellek yok");
    let frames = (max_end / FRAME_SIZE) as usize;
    let words = frames.div_ceil(64);
    // Bit eşlemin hemen ardına paylaşım sayaçları (çerçeve başına u16) konur.
    let bitmap_frames = (words * 8 + frames * 2).div_ceil(FRAME_SIZE as usize);

    let bitmap_region = entries
        .iter()
        .find(|entry| usable(entry) && entry.base >= MIN_BITMAP_ADDRESS && entry.length >= bitmap_frames as u64 * FRAME_SIZE)
        .expect("bit esleme icin yeterli buyuklukte bolge yok");
    let bitmap_phys = bitmap_region.base;

    let mut pmm = PMM.lock();
    pmm.bitmap = boot::phys_to_virt(bitmap_phys) as *mut u64;
    pmm.shares = unsafe { pmm.bitmap.add(words) } as *mut u16;
    unsafe { core::ptr::write_bytes(pmm.shares, 0, frames) };
    pmm.words = words;
    pmm.frames = frames;
    pmm.free = 0;
    pmm.hint = 0;

    for word in 0..words {
        unsafe { *pmm.bitmap.add(word) = u64::MAX };
    }
    for entry in entries.iter().filter(|entry| usable(entry)) {
        let first = (entry.base / FRAME_SIZE) as usize;
        let count = (entry.length / FRAME_SIZE) as usize;
        for frame in first..first + count {
            pmm.set_free(frame);
            pmm.free += 1;
        }
    }
    let bitmap_first = (bitmap_phys / FRAME_SIZE) as usize;
    for frame in bitmap_first..bitmap_first + bitmap_frames {
        pmm.set_used(frame);
        pmm.free -= 1;
    }
}

pub fn alloc_frame() -> Option<u64> {
    PMM.lock().alloc()
}

/// Fiziksel olarak ardışık `count` çerçeve ayırır; DMA tamponları için, genelde hiç serbest bırakılmaz.
pub fn alloc_contiguous(count: usize) -> Option<u64> {
    PMM.lock().alloc_contiguous(count)
}

/// Çerçevenin bir sahibi daha olduğunu kaydeder; her `share` için bir ek `free_frame` gerekir.
pub fn share_frame(phys: u64) {
    PMM.lock().share(phys);
}

/// Çerçevenin birden fazla sahibi var mı?
pub fn is_shared(phys: u64) -> bool {
    PMM.lock().is_shared(phys)
}

/// Bir sahibi bırakır; son sahip bıraktığında çerçeve gerçekten boşalır.
pub fn free_frame(phys: u64) {
    PMM.lock().free_frame(phys);
}

pub fn free_frames() -> usize {
    PMM.lock().free
}

pub fn total_frames() -> usize {
    PMM.lock().frames
}
