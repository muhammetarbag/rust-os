use core::arch::asm;
use core::sync::atomic::{AtomicBool, Ordering};

use crate::boot;
use crate::pmm;

pub const PRESENT: u64 = 1;
pub const WRITABLE: u64 = 1 << 1;
const HUGE: u64 = 1 << 7;
pub const NO_EXECUTE: u64 = 1 << 63;

const ADDRESS_MASK: u64 = 0x000f_ffff_ffff_f000;
const HUGE_1G_MASK: u64 = 0x000f_ffff_c000_0000;
const HUGE_2M_MASK: u64 = 0x000f_ffff_ffe0_0000;
const EFER: u32 = 0xC000_0080;
const EFER_NXE: u64 = 1 << 11;

static NX_ENABLED: AtomicBool = AtomicBool::new(false);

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

fn invalidate(virt: u64) {
    unsafe { asm!("invlpg [{}]", in(reg) virt, options(nostack, preserves_flags)) };
}

pub fn init() {
    NX_ENABLED.store(read_msr(EFER) & EFER_NXE != 0, Ordering::Relaxed);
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

/// `virt` sayfasını `phys` çerçevesine eşler. Eksik ara tablolar PMM'den alınır.
pub fn map(virt: u64, phys: u64, flags: u64) -> Result<(), MapError> {
    if virt % pmm::FRAME_SIZE != 0 || phys % pmm::FRAME_SIZE != 0 {
        return Err(MapError::Unaligned);
    }
    let flags = if nx_enabled() { flags } else { flags & !NO_EXECUTE };
    let indices = indices(virt);
    let mut current = read_cr3() & ADDRESS_MASK;

    for &index in &indices[..3] {
        let entry_ptr = unsafe { table(current).add(index) };
        let mut entry = unsafe { entry_ptr.read() };
        if entry & PRESENT == 0 {
            let frame = pmm::alloc_frame().ok_or(MapError::OutOfMemory)?;
            unsafe { core::ptr::write_bytes(table(frame), 0, 512) };
            entry = frame | PRESENT | WRITABLE;
            unsafe { entry_ptr.write(entry) };
        } else if entry & HUGE != 0 {
            return Err(MapError::HugePageInTheWay);
        }
        current = entry & ADDRESS_MASK;
    }

    let entry_ptr = unsafe { table(current).add(indices[3]) };
    if unsafe { entry_ptr.read() } & PRESENT != 0 {
        return Err(MapError::AlreadyMapped);
    }
    unsafe { entry_ptr.write(phys | flags | PRESENT) };
    invalidate(virt);
    Ok(())
}

/// Eşlemeyi kaldırır ve eşlenmiş çerçevenin fiziksel adresini döndürür.
/// Ara tablolar serbest bırakılmaz.
pub fn unmap(virt: u64) -> Result<u64, MapError> {
    if virt % pmm::FRAME_SIZE != 0 {
        return Err(MapError::Unaligned);
    }
    let indices = indices(virt);
    let mut current = read_cr3() & ADDRESS_MASK;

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
    invalidate(virt);
    Ok(entry & ADDRESS_MASK)
}

/// Sanal adresi, 1 GiB ve 2 MiB'lik büyük sayfalar dahil, fiziksel adrese çevirir.
pub fn translate(virt: u64) -> Option<u64> {
    let indices = indices(virt);
    let mut current = read_cr3() & ADDRESS_MASK;

    for (level, &index) in indices.iter().enumerate() {
        let entry = unsafe { table(current).add(index).read() };
        if entry & PRESENT == 0 {
            return None;
        }
        if level == 1 && entry & HUGE != 0 {
            return Some((entry & HUGE_1G_MASK) | (virt & 0x3FFF_FFFF));
        }
        if level == 2 && entry & HUGE != 0 {
            return Some((entry & HUGE_2M_MASK) | (virt & 0x1F_FFFF));
        }
        if level == 3 {
            return Some((entry & ADDRESS_MASK) | (virt & 0xFFF));
        }
        current = entry & ADDRESS_MASK;
    }
    None
}
