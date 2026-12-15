use alloc::string::String;
use alloc::vec::Vec;

use crate::elf::{self, ElfError, USER_TOP};
use crate::files::FdTable;
use crate::scheduler::{UserMemory, VmaBacking};
use crate::syscall::{self, SyscallFrame};
use crate::vmm::{self, AddressSpace};
use crate::{boot, cpu, pit, pmm, println, scheduler, vfs};

const USER_STACK_TOP: u64 = 0x0000_7FFF_FFFF_F000;
/// Başlangıçta eşlenen yığın sayfası (64 KiB); gerisi sayfa hatasıyla, en çok `USER_STACK_MAX_PAGES` (8 MiB) kadar büyür.
const USER_STACK_PAGES: u64 = 16;
const USER_STACK_MAX_PAGES: u64 = 2048;
/// Yığın büyümesi için `rsp`'nin altında izin verilen en büyük uzaklık (Linux'un sezgisine benzer): daha aşağıdaki
/// erişimler yığın taşması/yanlış işaretçi sayılır.
const STACK_GROWTH_SLACK: u64 = 64 * 1024 + 256;
const AT_NULL: u64 = 0;
const AT_PHDR: u64 = 3;
const AT_PHENT: u64 = 4;
const AT_PHNUM: u64 = 5;
const AT_PAGESZ: u64 = 6;
const AT_RANDOM: u64 = 25;
const PHDR_ENTRY_SIZE: u64 = 56;
const MAX_PATH: usize = 256;
const MAX_ARGS: usize = 96;
const MAX_SHEBANG_DEPTH: usize = 4;
const MAX_ARG_BYTES: usize = 16 * 1024;
const E2BIG: i64 = -7;
const WNOHANG: u64 = 1;
const WUNTRACED: u64 = 2;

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

/// `address`'i içeren yığın sayfasını (yığın bölgesindeyse ve eşli değilse) sıfırlı olarak eşler.
fn grow_stack(aspace: &AddressSpace, address: u64) -> bool {
    let bottom = USER_STACK_TOP - USER_STACK_MAX_PAGES * pmm::FRAME_SIZE;
    if address < bottom || address >= USER_STACK_TOP {
        return false;
    }
    let page = address & !(pmm::FRAME_SIZE - 1);
    if aspace.lookup(page).is_some() {
        return false;
    }
    let Some(frame) = pmm::alloc_frame() else {
        return false;
    };
    unsafe { core::ptr::write_bytes(boot::phys_to_virt(frame), 0, pmm::FRAME_SIZE as usize) };
    if aspace.map(page, frame, vmm::USER | vmm::WRITABLE | vmm::NO_EXECUTE).is_err() {
        pmm::free_frame(frame);
        return false;
    }
    true
}

/// Eşlenmemiş fakat VMA içinde olan kullanıcı sayfasını anonim sıfırlarla ya da dosyadan doldurur.
pub fn handle_vma_fault(address: u64, error_code: u64) -> bool {
    if address >= USER_TOP {
        return false;
    }
    let page = address & !(pmm::FRAME_SIZE - 1);
    let Some(aspace) = scheduler::current_aspace() else {
        return false;
    };
    let memory = scheduler::current_memory();
    let Some(vma) = memory.vma_at(page) else {
        return false;
    };
    let prot = vma.prot;
    if prot == 0 || error_code & 2 != 0 && prot & 2 == 0 || error_code & 16 != 0 && prot & 4 == 0 {
        return false;
    }
    let backing: Option<VmaBacking> = vma.backing.clone();
    let Some(frame) = pmm::alloc_frame() else {
        return false;
    };
    let target = boot::phys_to_virt(frame) as *mut u8;
    unsafe { core::ptr::write_bytes(target, 0, pmm::FRAME_SIZE as usize) };

    if let Some(backing) = backing {
        let Some(file_offset) = backing.file_offset.checked_add(page - vma.start) else {
            pmm::free_frame(frame);
            return false;
        };
        let interrupts_were_enabled = cpu::interrupts_enabled();
        if !interrupts_were_enabled {
            cpu::enable_interrupts();
        }
        let read_result = (|| {
            let mut loaded = 0usize;
            while loaded < pmm::FRAME_SIZE as usize {
                let buffer = unsafe {
                    core::slice::from_raw_parts_mut(target.add(loaded), pmm::FRAME_SIZE as usize - loaded)
                };
                let count = backing.resolved.fs.read(backing.resolved.inode, file_offset + loaded as u64, buffer)?;
                if count == 0 {
                    break;
                }
                loaded += count;
            }
            Ok::<(), vfs::Errno>(())
        })();
        if !interrupts_were_enabled {
            cpu::disable_interrupts();
        }
        if read_result.is_err() {
            pmm::free_frame(frame);
            return false;
        }
    }

    let mut flags = if prot == 0 { 0 } else { vmm::USER };
    if prot & 2 != 0 {
        flags |= vmm::WRITABLE;
    }
    if prot & 4 == 0 {
        flags |= vmm::NO_EXECUTE;
    }
    if aspace.map(page, frame, flags).is_err() {
        pmm::free_frame(frame);
        return false;
    }
    true
}

/// Ring 3'te eşli olmayan bir sayfaya erişim: adres yığın bölgesindeyse ve `rsp`'ye makul yakınsa yığın büyür
/// (`true`: komut yeniden denenir); aksi halde gerçek bir hata.
pub fn handle_stack_growth(address: u64, user_rsp: u64) -> bool {
    if address.saturating_add(STACK_GROWTH_SLACK) < user_rsp {
        return false;
    }
    let Some(aspace) = scheduler::current_aspace() else {
        return false;
    };
    grow_stack(&aspace, address)
}

/// Yeni sürecin yığınını SysV başlangıç düzeniyle doldurur: en üstte 16 rastgele bayt ve argüman
/// dizgeleri, altında `argc`, `argv[]`, NULL, `envp` (boş), NULL, `auxv` (AT_PHDR, AT_PHENT, AT_PHNUM,
/// AT_PAGESZ, AT_RANDOM, AT_NULL) ve `rsp` 16'ya hizalı olarak argc'yi gösterir.
fn setup_stack(aspace: &AddressSpace, args: &[&str], loaded: &elf::Loaded) -> Result<u64, SpawnError> {
    // libc'nin yığın koruyucusu için tohum. Güvenlik amaçlı değil: yalnızca zamanlayıcı sayacından türer.
    let mut seed = pit::ticks().wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
    let mut random = [0u8; 16];
    for byte in random.iter_mut() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        *byte = seed as u8;
    }
    let mut cursor = USER_STACK_TOP - random.len() as u64;
    write_user_memory(aspace, cursor, &random).ok_or(SpawnError::OutOfMemory)?;
    let random_address = cursor;

    let mut addresses = Vec::new();
    for arg in args.iter().rev() {
        cursor -= arg.len() as u64 + 1;
        // Yığın sayfaları sıfırlı olduğundan sonlandırıcı NUL kendiliğinden var.
        write_user_memory(aspace, cursor, arg.as_bytes()).ok_or(SpawnError::OutOfMemory)?;
        addresses.push(cursor);
    }
    addresses.reverse();

    let mut words = alloc::vec![args.len() as u64];
    words.extend(addresses);
    words.extend([0, 0]); // argv sonu, envp sonu
    if loaded.phdr != 0 {
        words.extend([AT_PHDR, loaded.phdr, AT_PHENT, PHDR_ENTRY_SIZE, AT_PHNUM, loaded.phnum]);
    }
    words.extend([AT_PAGESZ, pmm::FRAME_SIZE, AT_RANDOM, random_address, AT_NULL, 0]);
    let stack_pointer = (cursor - words.len() as u64 * 8) & !0xF;
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    write_user_memory(aspace, stack_pointer, &bytes).ok_or(SpawnError::OutOfMemory)?;
    Ok(stack_pointer)
}

struct Image {
    aspace: AddressSpace,
    entry: u64,
    stack_pointer: u64,
    /// İmajın sonu; `brk` yığını buradan başlar.
    brk_start: u64,
    segments: Vec<elf::Segment>,
}

/// `path`'teki programdan yeni bir adres alanı kurar. Dosya `#!yorumlayıcı [seçenek]` ile başlıyorsa yorumlayıcı
/// `[yorumlayıcı, seçenek, path, args[1..]]` argümanlarıyla başlatılır.
fn build_image(path: &str, args: &[&str]) -> Result<Image, SpawnError> {
    build_image_nested(path, args, 0)
}

fn build_image_nested(path: &str, args: &[&str], depth: usize) -> Result<Image, SpawnError> {
    let image = vfs::read_file(path).map_err(SpawnError::Fs)?;
    if image.starts_with(b"#!") {
        if depth >= MAX_SHEBANG_DEPTH {
            return Err(SpawnError::Fs(syscall::ELOOP));
        }
        let end = image.iter().take(256).position(|&byte| byte == b'\n').unwrap_or(image.len().min(256));
        let line = core::str::from_utf8(&image[2..end]).map_err(|_| SpawnError::Fs(syscall::EINVAL))?.trim();
        let mut parts = line.splitn(2, [' ', '\t']);
        let interpreter = parts.next().filter(|name| !name.is_empty()).ok_or(SpawnError::Fs(syscall::EINVAL))?;
        let option = parts.next().map(str::trim).filter(|option| !option.is_empty());
        let mut new_args: Vec<&str> = alloc::vec![interpreter];
        new_args.extend(option);
        new_args.push(path);
        new_args.extend(args.iter().skip(1).copied());
        return build_image_nested(interpreter, &new_args, depth + 1);
    }
    let aspace = AddressSpace::new().map_err(|_| SpawnError::OutOfMemory)?;
    let result = (|| {
        let loaded = elf::load(&aspace, &image).map_err(|error| match error {
            ElfError::OutOfMemory => SpawnError::OutOfMemory,
            other => SpawnError::BadImage(other),
        })?;
        map_user_stack(&aspace)?;
        let stack_pointer = setup_stack(&aspace, args, &loaded)?;
        Ok((loaded.entry, stack_pointer, loaded.image_end, loaded.segments))
    })();
    match result {
        Ok((entry, stack_pointer, brk_start, segments)) => Ok(Image {
            aspace,
            entry,
            stack_pointer,
            brk_start,
            segments,
        }),
        Err(error) => {
            aspace.destroy();
            Err(error)
        }
    }
}

/// `path`'teki programı `args` argümanlarıyla yeni bir süreç olarak başlatır; mevcut görev onun
/// ebeveyni olur. Konsola bağlı 0, 1, 2 tanımlayıcılarıyla ve ebeveynin çalışma dizinindedir.
pub fn spawn(path: &str, args: &[&str]) -> Result<u64, SpawnError> {
    let image = build_image(path, args)?;
    let frame = SyscallFrame::user_start(image.entry, image.stack_pointer);
    let name = args.first().copied().unwrap_or(path).into();
    let argv = args.iter().map(|arg| (*arg).into()).collect();
    Ok(scheduler::spawn_user(
        image.aspace,
        Some(scheduler::current_pid()),
        frame,
        FdTable::with_console(),
        scheduler::current_cwd(),
        UserMemory::with_image_maps(image.brk_start, image.segments),
        0,
        0,
        name,
        argv,
    ))
}

/// Verilen adres alanında `[ptr, ptr + len)` aralığının her sayfasını bulup `f(çekirdek işaretçisi, parça uzunluğu)`
/// çağırır. Eşlenmemiş, kullanıcıya açık olmayan ya da (`writable` ise) yazılamaz bir sayfada `None` döner.
fn for_each_chunk(aspace: &AddressSpace, ptr: u64, len: u64, writable: bool, mut f: impl FnMut(*mut u8, usize)) -> Option<()> {
    let end = ptr.checked_add(len)?;
    if end > USER_TOP {
        return None;
    }
    let mut address = ptr;
    while address < end {
        let (mut phys, mut flags) = match aspace.lookup(address) {
            Some(found) => found,
            None => {
                // Sistem çağrıları kullanıcı VMA'sının ilk sayfasına kendileri dokunabilir.
                if !handle_vma_fault(address, if writable { 2 } else { 0 })
                    && !grow_stack(aspace, address)
                {
                    return None;
                }
                aspace.lookup(address)?
            }
        };
        if flags & vmm::USER == 0 {
            return None;
        }
        // Kernel HHDM üzerinden doğrudan çerçeveye yazdığı için, paylaşılan (copy-on-write) bir sayfaya
        // yazmadan önce kopyayı kendimiz almalıyız; yoksa fork edilmiş diğer süreçlerin belleğini bozardık.
        if writable && flags & vmm::WRITABLE == 0 && flags & vmm::COPY_ON_WRITE != 0 {
            aspace.break_copy_on_write(address).ok()?;
            (phys, flags) = aspace.lookup(address)?;
        }
        if writable && flags & vmm::WRITABLE == 0 {
            return None;
        }
        let page_end = (address & !(pmm::FRAME_SIZE - 1)) + pmm::FRAME_SIZE;
        let chunk = page_end.min(end) - address;
        f(boot::phys_to_virt(phys), chunk as usize);
        address += chunk;
    }
    Some(())
}

fn write_user_memory(aspace: &AddressSpace, ptr: u64, data: &[u8]) -> Option<()> {
    let mut offset = 0;
    for_each_chunk(aspace, ptr, data.len() as u64, true, |destination, chunk| {
        unsafe { core::ptr::copy_nonoverlapping(data[offset..].as_ptr(), destination, chunk) };
        offset += chunk;
    })
}

/// Kullanıcı belleğinden `len` bayt kopyalar; her sayfa geçerli olmalı.
pub fn copy_from_user(ptr: u64, len: u64) -> Option<Vec<u8>> {
    let aspace = scheduler::current_aspace()?;
    let mut data = Vec::with_capacity(len as usize);
    for_each_chunk(&aspace, ptr, len, false, |source, chunk| {
        data.extend_from_slice(unsafe { core::slice::from_raw_parts(source, chunk) });
    })?;
    Some(data)
}

/// `data`'yı kullanıcı belleğine yazar; sayfalar kullanıcıya açık ve yazılabilir olmalı.
pub fn copy_to_user(ptr: u64, data: &[u8]) -> Option<()> {
    let aspace = scheduler::current_aspace()?;
    write_user_memory(&aspace, ptr, data)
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

/// `argv` işaretçi dizisini (NULL ile biten) ve gösterdiği dizgeleri okur.
fn copy_argv(argv_ptr: u64) -> Result<Vec<String>, i64> {
    let mut args = Vec::new();
    let mut total = 0;
    for index in 0..MAX_ARGS as u64 {
        let pointer_bytes = copy_from_user(argv_ptr.checked_add(index * 8).ok_or(syscall::EFAULT)?, 8).ok_or(syscall::EFAULT)?;
        let pointer = u64::from_le_bytes(pointer_bytes.try_into().map_err(|_| syscall::EFAULT)?);
        if pointer == 0 {
            return Ok(args);
        }
        let arg = copy_cstr_from_user(pointer).ok_or(syscall::EFAULT)?;
        total += arg.len() + 1;
        if total > MAX_ARG_BYTES {
            return Err(E2BIG);
        }
        args.push(arg);
    }
    Err(E2BIG)
}

/// Çağıran sürecin kopyasını oluşturur. Çocuk aynı noktadan 0 döndürerek devam eder.
pub fn fork(frame: &SyscallFrame) -> i64 {
    if scheduler::current_thread_count() > 1 {
        return syscall::EAGAIN;
    }
    let Some(parent_aspace) = scheduler::current_aspace() else {
        return syscall::EINVAL;
    };
    let Ok(child_aspace) = parent_aspace.duplicate() else {
        return syscall::ENOMEM;
    };
    let mut child_frame = *frame;
    child_frame.rax = 0;
    let (name, argv) = scheduler::current_process_metadata();
    scheduler::spawn_user(
        child_aspace,
        Some(scheduler::current_pid()),
        child_frame,
        scheduler::current_fds(),
        scheduler::current_cwd(),
        scheduler::current_memory(),
        scheduler::current_fs_base(),
        scheduler::current_pgid(),
        name,
        argv,
    ) as i64
}

/// Çağıran sürecin programını `path`'teki başka bir programla değiştirir. `argv_ptr` boşsa
/// argüman olarak yalnızca yol verilir. Başarılıysa `frame` yeni programın başlangıcına
/// yönlendirilir; açık dosya tanımlayıcıları ve çalışma dizini korunur.
pub fn exec(frame: &mut SyscallFrame, path_ptr: u64, argv_ptr: u64) -> i64 {
    if scheduler::current_thread_count() > 1 || scheduler::current_id() != scheduler::current_pid()
    {
        return syscall::EINVAL;
    }
    let Some(path) = copy_cstr_from_user(path_ptr) else {
        return syscall::EFAULT;
    };
    let path = scheduler::absolute_path(&path);
    let args = if argv_ptr == 0 {
        alloc::vec![path.clone()]
    } else {
        match copy_argv(argv_ptr) {
            Ok(args) => args,
            Err(errno) => return errno,
        }
    };
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();

    let image = match build_image(&path, &arg_refs) {
        Ok(image) => image,
        Err(SpawnError::Fs(errno)) => return errno,
        Err(SpawnError::OutOfMemory) => return syscall::ENOMEM,
        Err(SpawnError::BadImage(error)) => {
            println!("exec: gecersiz program imaji {:?}: {}", error, path);
            return syscall::EINVAL;
        }
    };

    if let Some(old) = scheduler::replace_aspace(image.aspace) {
        old.destroy();
    }
    scheduler::set_process_metadata(args.first().cloned().unwrap_or_else(|| path.clone()), args);
    scheduler::set_memory(UserMemory::with_image_maps(image.brk_start, image.segments));
    scheduler::reset_signals_on_exec();
    scheduler::set_current_fs_base(0);
    syscall::write_fs_base(0);
    *frame = SyscallFrame::user_start(image.entry, image.stack_pointer);
    0
}

pub fn clone_thread(
    frame: &SyscallFrame,
    flags: u64,
    stack: u64,
    parent_tid: u64,
    child_tid: u64,
    tls: u64,
) -> i64 {
    const CLONE_VM: u64 = 0x0000_0100;
    const CLONE_FS: u64 = 0x0000_0200;
    const CLONE_FILES: u64 = 0x0000_0400;
    const CLONE_SIGHAND: u64 = 0x0000_0800;
    const CLONE_THREAD: u64 = 0x0001_0000;
    const CLONE_SYSVSEM: u64 = 0x0004_0000;
    const CLONE_SETTLS: u64 = 0x0008_0000;
    const CLONE_PARENT_SETTID: u64 = 0x0010_0000;
    const CLONE_CHILD_CLEARTID: u64 = 0x0020_0000;
    const CLONE_DETACHED: u64 = 0x0040_0000;
    const CLONE_CHILD_SETTID: u64 = 0x0100_0000;
    const REQUIRED: u64 = CLONE_VM | CLONE_SIGHAND | CLONE_THREAD;
    const ALLOWED: u64 = REQUIRED
        | CLONE_FS
        | CLONE_FILES
        | CLONE_SYSVSEM
        | CLONE_SETTLS
        | CLONE_PARENT_SETTID
        | CLONE_CHILD_CLEARTID
        | CLONE_DETACHED
        | CLONE_CHILD_SETTID;

    if flags & !ALLOWED != 0
        || flags & REQUIRED != REQUIRED
        || flags & 0xff != 0
        || stack == 0
        || stack >= USER_TOP
        || (flags & CLONE_SETTLS != 0 && tls >= USER_TOP)
    {
        return syscall::EINVAL;
    }

    let fs_base = if flags & CLONE_SETTLS != 0 {
        tls
    } else {
        scheduler::current_fs_base()
    };
    let clear_tid = (flags & CLONE_CHILD_CLEARTID != 0).then_some(child_tid);
    let Some(tid) = scheduler::spawn_user_thread(
        *frame,
        stack,
        fs_base,
        clear_tid,
        flags & CLONE_FILES != 0,
        flags & CLONE_FS != 0,
    ) else {
        return syscall::EINVAL;
    };
    let tid_bytes = (tid as u32).to_le_bytes();
    if flags & CLONE_PARENT_SETTID != 0 && copy_to_user(parent_tid, &tid_bytes).is_none() {
        scheduler::cancel_user_thread(tid);
        return syscall::EFAULT;
    }
    if flags & CLONE_CHILD_SETTID != 0 && copy_to_user(child_tid, &tid_bytes).is_none() {
        scheduler::cancel_user_thread(tid);
        return syscall::EFAULT;
    }
    scheduler::ready_user_thread(tid);
    tid as i64
}

/// Linux `wait4(pid, status, 0)` benzeri: `pid <= 0` ise herhangi bir çocuk. Bittiğinde çocuğun
/// pid'ini döndürür, `status_ptr` boş değilse çıkış durumunu (`kod << 8`) oraya yazar.
pub fn wait4(pid: i64, status_ptr: u64, options: u64) -> i64 {
    let target = if pid > 0 { Some(pid as u64) } else { None };
    let outcome = scheduler::wait_event(target, options & WNOHANG == 0, options & WUNTRACED != 0);
    match outcome {
        Ok(None) => 0, // WNOHANG: çocuk var ama henüz bitmedi
        Ok(Some((child, event))) => {
            if status_ptr != 0 {
                // Çıkış: kod << 8. Durdurulma: (sinyal << 8) | 0x7f (Linux WIFSTOPPED biçimi).
                let status = match event {
                    scheduler::ChildEvent::Exited(code) => ((code & 0xFF) << 8) as u32,
                    scheduler::ChildEvent::Stopped(signal) => ((signal as u32 & 0xFF) << 8) | 0x7f,
                };
                if copy_to_user(status_ptr, &status.to_le_bytes()).is_none() {
                    return syscall::EFAULT;
                }
            }
            child as i64
        }
        Err(scheduler::WaitError::NoSuchChild) => syscall::ECHILD,
        Err(scheduler::WaitError::Interrupted) => syscall::EINTR,
    }
}

/// Ring 3'te bir sayfaya yazma girişimi başarısız oldu. Sayfa copy-on-write ise kopyalanır ve `true`
/// döner (komut yeniden denenir); aksi halde `false` (gerçek bir hata, süreç sonlandırılır).
pub fn handle_copy_on_write_fault(address: u64) -> bool {
    if address >= USER_TOP {
        return false;
    }
    let Some(aspace) = scheduler::current_aspace() else {
        return false;
    };
    let memory = scheduler::current_memory();
    if memory.vma_at(address).is_some_and(|vma| vma.prot & 2 == 0) {
        return false;
    }
    match aspace.break_copy_on_write(address) {
        Ok(handled) => handled,
        Err(_) => {
            println!("[surec {}] bellek yetersiz: copy-on-write kopyasi alinamadi", scheduler::current_id());
            false
        }
    }
}

/// Ring 3'te oluşan bir CPU istisnası: kernel'i durdurmadan yalnızca o süreci etkiler. Süreç ilgili sinyal
/// (SIGSEGV, SIGILL, SIGFPE...) için bir işleyici kurmuşsa sinyal bekleyen yapılıp dönülür (işleyici ring 3'e
/// dönmeden çağrılır); aksi halde süreç sonlandırılır ve bu fonksiyon dönmez.
pub fn user_fault(vector: u64, rip: u64, error_code: u64, fault_address: u64) {
    let (signal, address) = match vector {
        0 | 16 | 19 => (8, rip),         // SIGFPE
        6 => (4, rip),                   // SIGILL
        1 | 3 => (5, rip),               // SIGTRAP
        17 => (7, rip),                  // SIGBUS
        14 => (scheduler::SIGSEGV, fault_address),
        _ => (scheduler::SIGSEGV, 0),
    };
    if scheduler::raise_fault_signal(signal, address) {
        return;
    }
    kill_on_fault(vector, rip, error_code, fault_address)
}

fn kill_on_fault(vector: u64, rip: u64, error_code: u64, fault_address: u64) -> ! {
    let pid = scheduler::current_id();
    if vector == 14 {
        println!("[surec {}] sayfa hatasi adres={:#x} rip={:#x} hata={:#x}: sonlandirildi", pid, fault_address, rip, error_code);
    } else {
        println!("[surec {}] istisna {} rip={:#x} hata={:#x}: sonlandirildi", pid, vector, rip, error_code);
    }
    scheduler::exit_process(FAULT_EXIT_BASE + vector as i32)
}
