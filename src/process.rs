use alloc::string::String;
use alloc::vec::Vec;

use crate::elf::{self, ElfError, USER_TOP};
use crate::files::FdTable;
use crate::syscall::{self, SyscallFrame};
use crate::vmm::{self, AddressSpace};
use crate::{boot, cpu, pmm, println, scheduler, vfs};

const USER_STACK_TOP: u64 = 0x0000_7FFF_FFFF_F000;
const USER_STACK_PAGES: u64 = 16;
const MAX_PATH: usize = 256;

#[derive(Debug)]
pub enum SpawnError {
    Fs(i64),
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

/// `path`'teki programdan yeni bir adres alanı kurar. Dönen `u64` giriş noktasıdır.
fn build_image(path: &str) -> Result<(AddressSpace, u64), SpawnError> {
    let image = vfs::read_file(path).map_err(SpawnError::Fs)?;
    let aspace = AddressSpace::new().map_err(|_| SpawnError::OutOfMemory)?;
    let entry = match elf::load(&aspace, &image) {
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

/// `path`'teki programı yeni bir süreç olarak başlatır; mevcut görev onun ebeveyni olur.
/// Konsola bağlı 0, 1, 2 tanımlayıcılarıyla başlar.
pub fn spawn(path: &str) -> Result<u64, SpawnError> {
    let (aspace, entry) = build_image(path)?;
    // `_start` normal bir fonksiyon gibi çağrılmış sayılır: girişte rsp + 8 16'ya hizalı olmalı.
    let frame = SyscallFrame::user_start(entry, USER_STACK_TOP - 8);
    Ok(scheduler::spawn_user(aspace, Some(scheduler::current_id()), frame, FdTable::with_console()))
}

/// Kullanıcı bellek aralığının her sayfasını çağıran sürecin adres alanında bulur ve
/// `f(fiziksel adres, parça uzunluğu)` çağırır. Eşlenmemiş ya da kullanıcıya açık olmayan
/// (veya `writable` isteniyorsa yazılamaz) sayfada `None` döner.
fn for_each_user_chunk(ptr: u64, len: u64, writable: bool, mut f: impl FnMut(*mut u8, usize)) -> Option<()> {
    let end = ptr.checked_add(len)?;
    if end > USER_TOP {
        return None;
    }
    let aspace = scheduler::current_aspace()?;
    let mut address = ptr;
    while address < end {
        let (phys, flags) = aspace.lookup(address)?;
        if flags & vmm::USER == 0 || (writable && flags & vmm::WRITABLE == 0) {
            return None;
        }
        let page_end = (address & !(pmm::FRAME_SIZE - 1)) + pmm::FRAME_SIZE;
        let chunk = page_end.min(end) - address;
        f(boot::phys_to_virt(phys), chunk as usize);
        address += chunk;
    }
    Some(())
}

/// Kullanıcı belleğinden `len` bayt kopyalar; her sayfa geçerli olmalı.
pub fn copy_from_user(ptr: u64, len: u64) -> Option<Vec<u8>> {
    let mut data = Vec::with_capacity(len as usize);
    for_each_user_chunk(ptr, len, false, |source, chunk| {
        data.extend_from_slice(unsafe { core::slice::from_raw_parts(source, chunk) });
    })?;
    Some(data)
}

/// `data`'yı kullanıcı belleğine yazar; sayfalar kullanıcıya açık ve yazılabilir olmalı.
pub fn copy_to_user(ptr: u64, data: &[u8]) -> Option<()> {
    let mut offset = 0;
    for_each_user_chunk(ptr, data.len() as u64, true, |destination, chunk| {
        unsafe { core::ptr::copy_nonoverlapping(data[offset..].as_ptr(), destination, chunk) };
        offset += chunk;
    })
}

/// NUL ile biten bir kullanıcı dizgesini (en fazla `MAX_PATH - 1` bayt) okur.
pub fn copy_cstr_from_user(ptr: u64) -> Option<String> {
    let mut bytes = Vec::new();
    for offset in 0..MAX_PATH as u64 {
        let byte = copy_from_user(ptr.checked_add(offset)?, 1)?[0];
        if byte == 0 {
            return String::from_utf8(bytes).ok();
        }
        bytes.push(byte);
    }
    None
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
    scheduler::spawn_user(child_aspace, Some(scheduler::current_id()), child_frame, scheduler::current_fds()) as i64
}

/// Çağıran sürecin programını `path`'teki başka bir programla değiştirir. Başarılıysa
/// `frame` yeni programın başlangıcına yönlendirilir; açık dosya tanımlayıcıları korunur.
pub fn exec(frame: &mut SyscallFrame, path_ptr: u64) -> i64 {
    let Some(path) = copy_cstr_from_user(path_ptr) else {
        return syscall::EFAULT;
    };
    let (new_aspace, entry) = match build_image(&path) {
        Ok(result) => result,
        Err(SpawnError::Fs(errno)) => return errno,
        Err(SpawnError::OutOfMemory) => return syscall::ENOMEM,
        Err(SpawnError::BadImage(error)) => {
            println!("exec: gecersiz program imaji {:?}: {}", error, path);
            return syscall::EINVAL;
        }
    };

    if let Some(old) = scheduler::replace_aspace(new_aspace) {
        old.destroy();
    }
    *frame = SyscallFrame::user_start(entry, USER_STACK_TOP - 8);
    0
}

/// Linux `wait4(pid, status, 0)` benzeri: `pid <= 0` ise herhangi bir çocuk. Bittiğinde çocuğun
/// pid'ini döndürür, `status_ptr` boş değilse çıkış durumunu (`kod << 8`) oraya yazar.
pub fn wait4(pid: i64, status_ptr: u64) -> i64 {
    let target = if pid > 0 { Some(pid as u64) } else { None };
    match scheduler::wait(target) {
        Ok((child, code)) => {
            if status_ptr != 0 {
                let status = ((code & 0xFF) << 8) as u32;
                if copy_to_user(status_ptr, &status.to_le_bytes()).is_none() {
                    return syscall::EFAULT;
                }
            }
            child as i64
        }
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
