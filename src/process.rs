use alloc::string::String;
use alloc::vec::Vec;

use crate::elf::{self, ElfError, USER_TOP};
use crate::syscall::{self, SyscallFrame};
use crate::vmm::{self, AddressSpace};
use crate::{boot, cpu, initrd, pmm, print, println, scheduler};

const USER_STACK_TOP: u64 = 0x0000_7FFF_FFFF_F000;
const USER_STACK_PAGES: u64 = 16;
const MAX_PATH: u64 = 256;
const MAX_WRITE: u64 = 64 * 1024;

#[derive(Debug)]
pub enum SpawnError {
    NotFound,
    BadImage(ElfError),
    OutOfMemory,
}

/// Çıkış kodu: kullanıcı programı bir istisna yüzünden sonlandırılırsa 128 + vektör.
pub const FAULT_EXIT_BASE: i32 = 128;

fn map_user_stack(aspace: &AddressSpace) -> Result<(), SpawnError> {
    for page in 0..USER_STACK_PAGES {
        let frame = pmm::alloc_frame().ok_or(SpawnError::OutOfMemory)?;
        unsafe { core::ptr::write_bytes(boot::phys_to_virt(frame), 0, pmm::FRAME_SIZE as usize) };
        let virt = USER_STACK_TOP - (page + 1) * pmm::FRAME_SIZE;
        if aspace.map(virt, frame, vmm::USER | vmm::WRITABLE | vmm::NO_EXECUTE).is_err() {
            pmm::free_frame(frame);
            return Err(SpawnError::OutOfMemory);
        }
    }
    Ok(())
}

/// initrd'deki `name` programından yeni bir adres alanı kurar. Dönen `u64` giriş noktasıdır.
fn build_image(name: &str) -> Result<(AddressSpace, u64), SpawnError> {
    let image = initrd::find(name).ok_or(SpawnError::NotFound)?;
    let aspace = AddressSpace::new().map_err(|_| SpawnError::OutOfMemory)?;
    let entry = match elf::load(&aspace, image) {
        Ok(entry) => entry,
        Err(error) => {
            aspace.destroy();
            return Err(match error {
                ElfError::OutOfMemory => SpawnError::OutOfMemory,
                other => SpawnError::BadImage(other),
            });
        }
    };
    if let Err(error) = map_user_stack(&aspace) {
        aspace.destroy();
        return Err(error);
    }
    Ok((aspace, entry))
}

/// initrd'deki programı yeni bir süreç olarak başlatır; mevcut görev onun ebeveyni olur.
pub fn spawn(name: &str) -> Result<u64, SpawnError> {
    let (aspace, entry) = build_image(name)?;
    // `_start` normal bir fonksiyon gibi çağrılmış sayılır: girişte rsp + 8 16'ya hizalı olmalı.
    let frame = SyscallFrame::user_start(entry, USER_STACK_TOP - 8);
    Ok(scheduler::spawn_user(aspace, Some(scheduler::current_id()), frame))
}

/// Kullanıcı belleğinden `len` bayt kopyalar. Her sayfa, çağıran sürecin adres alanında
/// kullanıcı erişimine açık olarak eşlenmiş olmalı; aksi halde `None` döner.
pub fn copy_from_user(ptr: u64, len: u64) -> Option<Vec<u8>> {
    let end = ptr.checked_add(len)?;
    if end > USER_TOP {
        return None;
    }
    let aspace = scheduler::current_aspace()?;
    let mut data = Vec::with_capacity(len as usize);
    let mut address = ptr;
    while address < end {
        let (phys, flags) = aspace.lookup(address)?;
        if flags & vmm::USER == 0 {
            return None;
        }
        let page_end = (address & !(pmm::FRAME_SIZE - 1)) + pmm::FRAME_SIZE;
        let chunk = page_end.min(end) - address;
        let source = boot::phys_to_virt(phys);
        data.extend_from_slice(unsafe { core::slice::from_raw_parts(source, chunk as usize) });
        address += chunk;
    }
    Some(data)
}

pub fn sys_write(fd: u64, ptr: u64, len: u64) -> i64 {
    if fd != 1 && fd != 2 {
        return syscall::EBADF;
    }
    if len > MAX_WRITE {
        return syscall::EINVAL;
    }
    match copy_from_user(ptr, len) {
        Some(data) => {
            print!("{}", String::from_utf8_lossy(&data));
            len as i64
        }
        None => syscall::EFAULT,
    }
}

/// Çağıran sürecin kopyasını oluşturur. Çocuk aynı noktadan 0 döndürerek devam eder.
pub fn fork(frame: &SyscallFrame) -> i64 {
    let Some(parent_aspace) = scheduler::current_aspace() else {
        return syscall::EINVAL;
    };
    let Ok(child_aspace) = parent_aspace.duplicate() else {
        return syscall::ENOMEM;
    };
    let mut child_frame = *frame;
    child_frame.rax = 0;
    scheduler::spawn_user(child_aspace, Some(scheduler::current_id()), child_frame) as i64
}

/// Çağıran sürecin programını initrd'deki başka bir programla değiştirir. Başarılıysa
/// `frame` yeni programın başlangıcına yönlendirilir (çağıran bir daha dönmez, yeni program çalışır).
pub fn exec(frame: &mut SyscallFrame, path_ptr: u64, path_len: u64) -> i64 {
    if path_len == 0 || path_len > MAX_PATH {
        return syscall::EINVAL;
    }
    let Some(path) = copy_from_user(path_ptr, path_len) else {
        return syscall::EFAULT;
    };
    let Ok(name) = core::str::from_utf8(&path) else {
        return syscall::EINVAL;
    };
    let (new_aspace, entry) = match build_image(name) {
        Ok(result) => result,
        Err(SpawnError::NotFound) => return syscall::ENOENT,
        Err(SpawnError::OutOfMemory) => return syscall::ENOMEM,
        Err(SpawnError::BadImage(error)) => {
            println!("exec: gecersiz program imaji {:?}: {}", error, name);
            return syscall::EINVAL;
        }
    };

    if let Some(old) = scheduler::replace_aspace(new_aspace) {
        old.destroy();
    }
    *frame = SyscallFrame::user_start(entry, USER_STACK_TOP - 8);
    0
}

/// `pid` 0 ise herhangi bir çocuğu bekler. Çıkış kodunu döndürür.
pub fn wait(pid: u64) -> i64 {
    let target = if pid == 0 { None } else { Some(pid) };
    match scheduler::wait(target) {
        Ok((_, code)) => code as i64,
        Err(scheduler::WaitError::NoSuchChild) => syscall::ECHILD,
    }
}

/// Ring 3'te oluşan bir CPU istisnası: kernel'i durdurmadan yalnızca o süreci sonlandırır.
pub fn kill_on_fault(vector: u64, rip: u64, error_code: u64) -> ! {
    let pid = scheduler::current_id();
    if vector == 14 {
        println!("[surec {}] sayfa hatasi adres={:#x} rip={:#x} hata={:#x}: sonlandirildi", pid, cpu::read_cr2(), rip, error_code);
    } else {
        println!("[surec {}] istisna {} rip={:#x} hata={:#x}: sonlandirildi", pid, vector, rip, error_code);
    }
    scheduler::exit_process(FAULT_EXIT_BASE + vector as i32)
}
