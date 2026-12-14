use alloc::vec::Vec;

use crate::boot;
use crate::pmm;
use crate::vmm::{self, AddressSpace};

pub const USER_TOP: u64 = 0x0000_8000_0000_0000;
const USER_MIN: u64 = 0x1000;

const ET_EXEC: u16 = 2;
const EM_X86_64: u16 = 0x3E;
const PT_LOAD: u32 = 1;
const PF_X: u32 = 1;
const PF_W: u32 = 2;

#[derive(Debug)]
pub enum ElfError {
    Malformed,
    Unsupported,
    BadAddress,
    OutOfMemory,
}

fn read<const N: usize>(image: &[u8], offset: usize) -> Result<[u8; N], ElfError> {
    let end = offset.checked_add(N).ok_or(ElfError::Malformed)?;
    image.get(offset..end).ok_or(ElfError::Malformed)?.try_into().map_err(|_| ElfError::Malformed)
}

fn u16_at(image: &[u8], offset: usize) -> Result<u16, ElfError> {
    Ok(u16::from_le_bytes(read(image, offset)?))
}

fn u32_at(image: &[u8], offset: usize) -> Result<u32, ElfError> {
    Ok(u32::from_le_bytes(read(image, offset)?))
}

fn u64_at(image: &[u8], offset: usize) -> Result<u64, ElfError> {
    Ok(u64::from_le_bytes(read(image, offset)?))
}

/// Yüklenmiş bir programın başlangıç bilgileri.
pub struct Loaded {
    pub entry: u64,
    /// Sayfa hizalı imaj sonu; `brk` yığınının başlangıcı.
    pub image_end: u64,
    /// Program başlıklarının bellekteki adresi (`AT_PHDR`); bellekte yoksa 0.
    pub phdr: u64,
    pub phnum: u64,
    pub segments: Vec<Segment>,
}

#[derive(Clone, Copy)]
pub struct Segment {
    pub start: u64,
    pub end: u64,
    pub flags: u32,
}

/// ET_EXEC bir x86_64 ELF'i `aspace` içine yükler. Hata durumunda `aspace` kısmen dolu kalabilir;
/// çağıran `destroy` etmelidir.
pub fn load(aspace: &AddressSpace, image: &[u8]) -> Result<Loaded, ElfError> {
    if image.get(0..4) != Some(b"\x7fELF") || image.get(4) != Some(&2) || image.get(5) != Some(&1) {
        return Err(ElfError::Malformed);
    }
    if u16_at(image, 16)? != ET_EXEC || u16_at(image, 18)? != EM_X86_64 {
        return Err(ElfError::Unsupported);
    }
    let entry = u64_at(image, 24)?;
    let phoff = u64_at(image, 32)? as usize;
    let phentsize = u16_at(image, 54)? as usize;
    let phnum = u16_at(image, 56)? as usize;
    if phentsize != 56 {
        return Err(ElfError::Unsupported);
    }
    if !(USER_MIN..USER_TOP).contains(&entry) {
        return Err(ElfError::BadAddress);
    }

    let mut image_end = 0;
    let mut phdr = 0;
    let mut segments = Vec::new();
    for index in 0..phnum {
        let header = phoff + index * phentsize;
        if u32_at(image, header)? != PT_LOAD {
            continue;
        }
        let flags = u32_at(image, header + 4)?;
        let offset = u64_at(image, header + 8)? as usize;
        let vaddr = u64_at(image, header + 16)?;
        let filesz = u64_at(image, header + 32)? as usize;
        let memsz = u64_at(image, header + 40)?;
        load_segment(aspace, image, flags, offset, vaddr, filesz, memsz)?;
        image_end = image_end.max(vaddr + memsz);
        segments.push(Segment {
            start: vaddr & !(pmm::FRAME_SIZE - 1),
            end: (vaddr + memsz + pmm::FRAME_SIZE - 1) & !(pmm::FRAME_SIZE - 1),
            flags,
        });
        if phdr == 0 && phoff >= offset && phoff + phnum * phentsize <= offset + filesz {
            phdr = vaddr + (phoff - offset) as u64;
        }
    }
    Ok(Loaded {
        entry,
        image_end: (image_end + pmm::FRAME_SIZE - 1) & !(pmm::FRAME_SIZE - 1),
        phdr,
        phnum: phnum as u64,
        segments,
    })
}

fn load_segment(aspace: &AddressSpace, image: &[u8], flags: u32, offset: usize, vaddr: u64, filesz: usize, memsz: u64) -> Result<(), ElfError> {
    let end = vaddr.checked_add(memsz).ok_or(ElfError::BadAddress)?;
    if memsz == 0 || vaddr < USER_MIN || end > USER_TOP || filesz as u64 > memsz {
        return Err(ElfError::BadAddress);
    }
    let file_end = offset.checked_add(filesz).ok_or(ElfError::Malformed)?;
    let file_data = image.get(offset..file_end).ok_or(ElfError::Malformed)?;

    let mut page_flags = vmm::USER;
    if flags & PF_W != 0 {
        page_flags |= vmm::WRITABLE;
    }
    if flags & PF_X == 0 {
        page_flags |= vmm::NO_EXECUTE;
    }

    let first_page = vaddr & !(pmm::FRAME_SIZE - 1);
    let mut page = first_page;
    while page < end {
        // Bazı bağlayıcılar (ör. tcc) ardışık segmentleri aynı sayfaya yerleştirir: sayfa daha önce
        // başka bir segmentle eşlendiyse aynı çerçeveyi kullanır, bayrakları birleştiririz.
        let (frame, reused) = match aspace.lookup(page) {
            Some((phys, existing)) => {
                let mut merged = page_flags | (existing & vmm::WRITABLE);
                if existing & vmm::NO_EXECUTE == 0 {
                    merged &= !vmm::NO_EXECUTE;
                }
                aspace.set_flags(page, merged).map_err(|_| ElfError::Malformed)?;
                (phys & !(pmm::FRAME_SIZE - 1), true)
            }
            None => {
                let frame = pmm::alloc_frame().ok_or(ElfError::OutOfMemory)?;
                unsafe { core::ptr::write_bytes(boot::phys_to_virt(frame), 0, pmm::FRAME_SIZE as usize) };
                (frame, false)
            }
        };

        // Bu sayfanın kapsadığı [vaddr, vaddr + filesz) dilimini dosyadan kopyala.
        let copy_start = page.max(vaddr);
        let copy_end = (page + pmm::FRAME_SIZE).min(vaddr + filesz as u64);
        if copy_start < copy_end {
            let source = &file_data[(copy_start - vaddr) as usize..(copy_end - vaddr) as usize];
            unsafe {
                core::ptr::copy_nonoverlapping(source.as_ptr(), boot::phys_to_virt(frame).add((copy_start - page) as usize), source.len());
            }
        }

        if !reused {
            if let Err(error) = aspace.map(page, frame, page_flags) {
                pmm::free_frame(frame);
                return Err(match error {
                    vmm::MapError::OutOfMemory => ElfError::OutOfMemory,
                    _ => ElfError::Malformed,
                });
            }
        }
        page += pmm::FRAME_SIZE;
    }
    Ok(())
}
