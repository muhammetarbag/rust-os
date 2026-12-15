//! Linux x86_64 sistem çağrı uyumluluk katmanı: musl gibi bir libc'nin (ve onunla derlenmiş
//! programların) ihtiyaç duyduğu çağrıların bir alt kümesi. Ana tablodaki (`syscall.rs`) çağrılar
//! dışındakiler buraya düşer; burada da olmayanlar `ENOSYS` döner.

use alloc::vec::Vec;

use crate::elf::USER_TOP;
use crate::scheduler::{self, UserMemory, Vma, VmaBacking};
use crate::syscall::{self, EBADF, EFAULT, EINVAL, ENOMEM, ENOSYS, ENOTTY, ESRCH, SyscallFrame};
use crate::vfs::{self, Errno};
use crate::vmm::{self, AddressSpace};
use crate::{boot, pit, pmm, process, sysfile, sysnet, tty};

const SYS_POLL: u64 = 7;
const SYS_SELECT: u64 = 23;
const SYS_PSELECT6: u64 = 270;
const SYS_PPOLL: u64 = 271;
const SYS_KILL: u64 = 62;
const SYS_SETPGID: u64 = 109;
const SYS_GETPGRP: u64 = 111;
const SYS_GETPGID: u64 = 121;
/// Bu OS'a özgü: terminalin ön plan süreç grubunu ayarlar (0 = yok).
const SYS_TCSETPGRP: u64 = 402;
/// Bu OS'a özgü: boş fiziksel çerçeve sayısını döndürür (testler için).
const SYS_MEMINFO: u64 = 403;
/// Bu OS'a özgü: ağ geçidine/bir IPv4 adresine ICMP yankı isteği gönderir (404) ve ağ bilgisini verir (405).
const SYS_PING: u64 = 404;
const SYS_NETINFO: u64 = 405;
/// Bu OS'a özgü: TCP paket kaybı düğmesi ve yeniden gönderim sayaçları (testler için).
const SYS_NETDROP: u64 = 406;
/// Bu OS'a özgü: disk istek sayaçları ve ext2 blok önbelleği denetimi.
const SYS_DISKSTAT: u64 = 407;
/// Bu OS'a özgü: çekirdek yığınında özyineleme (koruma sayfası testi).
const SYS_KSTACK_TEST: u64 = 408;
/// Bu OS'a özgü: ağ kartı kesmesini aç/kapat/sorgula.
const SYS_NETIRQ: u64 = 409;
/// Bu OS'a özgü: çekirdek sayısı, çalışan ek çekirdek ve nabız sayacı (SMP başlangıcı).
const SYS_CPUINFO: u64 = 410;
const SYS_TCPSTATS: u64 = 411;
const SYS_DNSCACHE: u64 = 412;
const SYS_DISKIRQ: u64 = 413;
const SYS_DIRTY: u64 = 414;
const SYS_SYNC: u64 = 162;
const SYS_SYNCFS: u64 = 306;
const SYS_GETCPU: u64 = 309;
const SYS_SOCKET: u64 = 41;
const SYS_SENDTO: u64 = 44;
const SYS_RECVFROM: u64 = 45;
const SYS_CONNECT: u64 = 42;
const SYS_ACCEPT: u64 = 43;
const SYS_SHUTDOWN: u64 = 48;
const SYS_BIND: u64 = 49;
const SYS_LISTEN: u64 = 50;
const SYS_SETSOCKOPT: u64 = 54;
const SYS_SOCKETPAIR: u64 = 53;
const SYS_ACCEPT4: u64 = 288;
const SYS_FSYNC: u64 = 74;
const SYS_FDATASYNC: u64 = 75;
const SYS_TRUNCATE: u64 = 76;
const SYS_FTRUNCATE: u64 = 77;
const SYS_RENAME: u64 = 82;
const SYS_UTIMENSAT: u64 = 280;
const SYS_FCNTL: u64 = 72;
const SYS_ACCESS: u64 = 21;
const SYS_MMAP: u64 = 9;
const SYS_MPROTECT: u64 = 10;
const SYS_MUNMAP: u64 = 11;
const SYS_BRK: u64 = 12;
const SYS_RT_SIGACTION: u64 = 13;
const SYS_RT_SIGPROCMASK: u64 = 14;
const SYS_RT_SIGRETURN: u64 = 15;
const SYS_PAUSE: u64 = 34;
const SYS_LINK: u64 = 86;
const SYS_SYMLINK: u64 = 88;
const SYS_CHOWN: u64 = 92;
const SYS_FCHOWN: u64 = 93;
const SYS_LCHOWN: u64 = 94;
const SYS_FCHOWNAT: u64 = 260;
const SYS_RT_SIGSUSPEND: u64 = 130;
const SYS_ALARM: u64 = 37;
const SYS_SETITIMER: u64 = 38;
const SYS_TKILL: u64 = 200;
const SYS_TGKILL: u64 = 234;
const SYS_IOCTL: u64 = 16;
const SYS_READV: u64 = 19;
const SYS_WRITEV: u64 = 20;
const SYS_MREMAP: u64 = 25;
const SYS_MADVISE: u64 = 28;
const SYS_DUP: u64 = 32;
const SYS_NANOSLEEP: u64 = 35;
const SYS_SCHED_YIELD: u64 = 24;
const SYS_FUTEX: u64 = 202;
const SYS_CLONE: u64 = 56;
const SYS_VFORK: u64 = 58;
const SYS_UNAME: u64 = 63;
const SYS_LSTAT: u64 = 6;
const SYS_READLINK: u64 = 89;
const SYS_CHMOD: u64 = 90;
const SYS_FCHMOD: u64 = 91;
const SYS_UMASK: u64 = 95;
const SYS_GETTIMEOFDAY: u64 = 96;
const SYS_GETUID: u64 = 102;
const SYS_GETGID: u64 = 104;
const SYS_GETEUID: u64 = 107;
const SYS_GETEGID: u64 = 108;
const SYS_GETPPID: u64 = 110;
const SYS_SIGALTSTACK: u64 = 131;
const SYS_ARCH_PRCTL: u64 = 158;
const SYS_GETTID: u64 = 186;
const SYS_TIME: u64 = 201;
const SYS_GETDENTS64: u64 = 217;
const SYS_EPOLL_WAIT: u64 = 232;
const SYS_EPOLL_CTL: u64 = 233;
const SYS_EPOLL_PWAIT: u64 = 281;
const SYS_EPOLL_CREATE1: u64 = 291;
const SYS_EPOLL_CREATE: u64 = 213;
const SYS_READLINKAT: u64 = 267;
const SYS_SET_TID_ADDRESS: u64 = 218;
const SYS_SET_ROBUST_LIST: u64 = 273;
const SYS_CLOCK_GETTIME: u64 = 228;
const SYS_EXIT_GROUP: u64 = 231;
const SYS_OPENAT: u64 = 257;
const SYS_NEWFSTATAT: u64 = 262;
const SYS_DUP3: u64 = 292;
const SYS_PIPE2: u64 = 293;
const SYS_GETRANDOM: u64 = 318;

const PAGE: u64 = pmm::FRAME_SIZE;
const PROT_READ: u64 = 1;
const PROT_WRITE: u64 = 2;
const PROT_EXEC: u64 = 4;
const MAP_SHARED: u64 = 0x01;
const MAP_PRIVATE: u64 = 0x02;
const MAP_FIXED: u64 = 0x10;
const MAP_ANONYMOUS: u64 = 0x20;
const MAX_MAPPING: u64 = 256 * 1024 * 1024;
const MAX_BRK_GROWTH: u64 = 128 * 1024 * 1024;
const USER_STACK_TOP: u64 = 0x0000_7FFF_FFFF_F000;
const USER_STACK_MAX_PAGES: u64 = 2048;
const MMAP_LIMIT: u64 = USER_STACK_TOP - USER_STACK_MAX_PAGES * PAGE;
const ARCH_SET_FS: u64 = 0x1002;
const ARCH_GET_FS: u64 = 0x1003;
const TCGETS: u64 = 0x5401;
const TCSETS: u64 = 0x5402;
const TCSETSW: u64 = 0x5403;
const TCSETSF: u64 = 0x5404;
const TIOCSPGRP: u64 = 0x5410;
const TIOCGPGRP: u64 = 0x540f;
const TIOCGWINSZ: u64 = 0x5413;
const TIOCSWINSZ: u64 = 0x5414;
const FIONREAD: u64 = 0x541b;
const TIOCGPTN: u64 = 0x8004_5430;
const TIOCSPTLCK: u64 = 0x4004_5431;
const AT_EMPTY_PATH: u64 = 0x1000;
const AT_SYMLINK_NOFOLLOW: u64 = 0x100;
const F_DUPFD: u64 = 0;
const F_GETFD: u64 = 1;
const F_SETFD: u64 = 2;
const F_GETFL: u64 = 3;
const F_SETFL: u64 = 4;
const F_DUPFD_CLOEXEC: u64 = 1030;
const SIGCHLD_ONLY_MASK: u64 = 0xFF;
const ENODEV: i64 = -19;
const TICKS_PER_SECOND: u64 = 100;

fn round_up(value: u64) -> u64 {
    (value + PAGE - 1) & !(PAGE - 1)
}

fn page_flags(prot: u64) -> u64 {
    let mut flags = if prot == 0 { 0 } else { vmm::USER };
    if prot & PROT_WRITE != 0 {
        flags |= vmm::WRITABLE;
    }
    if prot & PROT_EXEC == 0 {
        flags |= vmm::NO_EXECUTE;
    }
    flags
}

fn result(value: Result<i64, Errno>) -> i64 {
    value.unwrap_or_else(|error| error)
}

fn read_u64(ptr: u64) -> Result<u64, Errno> {
    let bytes = process::copy_from_user(ptr, 8).ok_or(EFAULT)?;
    Ok(u64::from_le_bytes(bytes.try_into().map_err(|_| EFAULT)?))
}

/// `[start, start + length)` sayfalarını sıfırlı yeni çerçevelerle eşler. Hata olursa eşlenenleri geri alır.
fn map_range(aspace: &AddressSpace, start: u64, length: u64, flags: u64) -> Result<(), Errno> {
    let mut mapped = 0;
    while mapped < length {
        let frame = match pmm::alloc_frame() {
            Some(frame) => frame,
            None => {
                unmap_range(aspace, start, mapped);
                return Err(ENOMEM);
            }
        };
        unsafe { core::ptr::write_bytes(boot::phys_to_virt(frame), 0, PAGE as usize) };
        if aspace.map(start + mapped, frame, flags).is_err() {
            pmm::free_frame(frame);
            unmap_range(aspace, start, mapped);
            return Err(ENOMEM);
        }
        mapped += PAGE;
    }
    Ok(())
}

/// Aralıktaki eşlenmiş sayfaları kaldırır ve çerçevelerini serbest bırakır (eşlenmemişler atlanır).
fn unmap_range(aspace: &AddressSpace, start: u64, length: u64) {
    let mut offset = 0;
    while offset < length {
        if let Ok(frame) = aspace.unmap(start + offset) {
            pmm::free_frame(frame);
        }
        offset += PAGE;
    }
}

fn find_mmap_range(memory: &UserMemory, aspace: &AddressSpace, length: u64) -> Result<u64, Errno> {
    let mut cursor = UserMemory::MMAP_BASE;
    loop {
        let end = cursor
            .checked_add(length)
            .filter(|&end| end <= MMAP_LIMIT)
            .ok_or(ENOMEM)?;
        if let Some(vma) = memory
            .vmas
            .iter()
            .find(|vma| vma.start < end && cursor < vma.end)
        {
            cursor = vma.end;
            continue;
        }
        let mut page = cursor;
        let mut collision = None;
        while page < end {
            if aspace.lookup(page).is_some() {
                collision = Some(page);
                break;
            }
            page += PAGE;
        }
        if let Some(page) = collision {
            cursor = page.checked_add(PAGE).ok_or(ENOMEM)?;
            continue;
        }
        return Ok(cursor);
    }
}

fn sys_mmap(
    address: u64,
    length: u64,
    prot: u64,
    flags: u64,
    fd: u64,
    offset: u64,
) -> Result<i64, Errno> {
    if length == 0 || prot & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0 {
        return Err(EINVAL);
    }
    if flags & MAP_SHARED != 0 {
        return Err(ENODEV);
    }
    if flags & MAP_PRIVATE == 0 || flags & !(MAP_PRIVATE | MAP_FIXED | MAP_ANONYMOUS) != 0 {
        return Err(EINVAL);
    }
    let length = length
        .checked_add(PAGE - 1)
        .map(|length| length & !(PAGE - 1))
        .ok_or(EINVAL)?;
    if length > MAX_MAPPING {
        return Err(ENOMEM);
    }
    if flags & MAP_ANONYMOUS == 0 && offset % PAGE != 0 {
        return Err(EINVAL);
    }
    if flags & MAP_ANONYMOUS == 0 && offset.checked_add(length).is_none() {
        return Err(EINVAL);
    }
    let aspace = scheduler::current_aspace().ok_or(EINVAL)?;
    let mut memory = scheduler::current_memory();
    let backing = if flags & MAP_ANONYMOUS == 0 {
        let handle = scheduler::current_fd(usize::try_from(fd).map_err(|_| EBADF)?).ok_or(EBADF)?;
        Some(VmaBacking {
            resolved: handle.mmap_backing()?,
            file_offset: offset,
        })
    } else {
        None
    };

    let start = if flags & MAP_FIXED != 0 {
        if address % PAGE != 0 {
            return Err(EINVAL);
        }
        let end = address
            .checked_add(length)
            .filter(|&end| end <= USER_TOP)
            .ok_or(ENOMEM)?;
        let stack_bottom = USER_STACK_TOP - USER_STACK_MAX_PAGES * PAGE;
        if address < round_up(memory.brk) && end > memory.brk_start
            || address < USER_STACK_TOP && end > stack_bottom
        {
            return Err(ENOMEM);
        }
        memory.remove_vma_range(address, end);
        unmap_range(&aspace, address, length);
        address
    } else {
        find_mmap_range(&memory, &aspace, length)?
    };
    let end = start
        .checked_add(length)
        .filter(|&end| end <= USER_TOP)
        .ok_or(ENOMEM)?;
    if !memory.add_vma(Vma {
        start,
        end,
        prot: prot as u8,
        flags: flags as u32,
        backing,
    }) {
        return Err(ENOMEM);
    }
    scheduler::set_memory(memory);
    Ok(start as i64)
}

fn sys_munmap(address: u64, length: u64) -> Result<i64, Errno> {
    if address % PAGE != 0 || length == 0 {
        return Err(EINVAL);
    }
    let length = length
        .checked_add(PAGE - 1)
        .map(|length| length & !(PAGE - 1))
        .ok_or(EINVAL)?;
    let end = address
        .checked_add(length)
        .filter(|&end| end <= USER_TOP)
        .ok_or(ENOMEM)?;
    let aspace = scheduler::current_aspace().ok_or(EINVAL)?;
    unmap_range(&aspace, address, length);
    let mut memory = scheduler::current_memory();
    memory.remove_vma_range(address, end);
    scheduler::set_memory(memory);
    Ok(0)
}

fn sys_mprotect(address: u64, length: u64, prot: u64) -> Result<i64, Errno> {
    if address % PAGE != 0 || length == 0 || prot & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0 {
        return Err(EINVAL);
    }
    let length = length
        .checked_add(PAGE - 1)
        .map(|length| length & !(PAGE - 1))
        .ok_or(EINVAL)?;
    let end = address
        .checked_add(length)
        .filter(|&end| end <= USER_TOP)
        .ok_or(ENOMEM)?;
    let aspace = scheduler::current_aspace().ok_or(EINVAL)?;
    let mut memory = scheduler::current_memory();
    let mut page = address;
    while page < end {
        if memory.vma_at(page).is_none() && aspace.lookup(page).is_none() {
            return Err(ENOMEM);
        }
        page += PAGE;
    }
    let batch = length / PAGE > 32;
    page = address;
    while page < end {
        if aspace.lookup(page).is_some() {
            let result = if batch {
                aspace.set_flags_no_flush(page, page_flags(prot))
            } else {
                aspace.set_flags(page, page_flags(prot))
            };
            result.map_err(|_| ENOMEM)?;
        }
        page += PAGE;
    }
    memory.protect_vma_range(address, end, prot as u8);
    scheduler::set_memory(memory);
    if batch {
        crate::smp::tlb_shootdown(0);
    }
    Ok(0)
}

/// `brk(0)` mevcut sonu verir. Büyütme/küçültme başarısız olursa eski değer döner (Linux gibi).
fn sys_brk(address: u64) -> i64 {
    let mut memory = scheduler::current_memory();
    if address == 0 || address < memory.brk_start || address > memory.brk_start + MAX_BRK_GROWTH {
        return memory.brk as i64;
    }
    let Some(aspace) = scheduler::current_aspace() else {
        return memory.brk as i64;
    };
    let old_top = round_up(memory.brk);
    let new_top = round_up(address);
    if new_top > old_top {
        if map_range(
            &aspace,
            old_top,
            new_top - old_top,
            vmm::USER | vmm::WRITABLE | vmm::NO_EXECUTE,
        )
        .is_err()
        {
            return memory.brk as i64;
        }
    } else if new_top < old_top {
        unmap_range(&aspace, new_top, old_top - new_top);
    }
    memory.brk = address;
    scheduler::set_memory(memory);
    address as i64
}

/// `kill(pid, sinyal)`: pid > 0 o süreç, 0 çağıranın grubu, < -1 o grup. Sinyal 0 yalnızca varlık denetler.
fn sys_kill(pid: i64, signal: i64) -> Result<i64, Errno> {
    let signal = i32::try_from(signal).map_err(|_| EINVAL)?;
    if pid > 0 {
        scheduler::send_signal(pid as u64, signal)?;
        return Ok(0);
    }
    let group = if pid == 0 {
        scheduler::current_pgid()
    } else {
        pid.unsigned_abs()
    };
    if !(0..=64).contains(&signal) {
        return Err(EINVAL);
    }
    if scheduler::send_signal_group(group, signal) == 0 {
        return Err(ESRCH);
    }
    Ok(0)
}

fn sys_tkill(tid: i64, signal: i64) -> Result<i64, Errno> {
    let tid = u64::try_from(tid).map_err(|_| EINVAL)?;
    let signal = i32::try_from(signal).map_err(|_| EINVAL)?;
    scheduler::send_thread_signal(None, tid, signal)?;
    Ok(0)
}

fn sys_tgkill(tgid: i64, tid: i64, signal: i64) -> Result<i64, Errno> {
    let tgid = u64::try_from(tgid).map_err(|_| EINVAL)?;
    let tid = u64::try_from(tid).map_err(|_| EINVAL)?;
    let signal = i32::try_from(signal).map_err(|_| EINVAL)?;
    scheduler::send_thread_signal(Some(tgid), tid, signal)?;
    Ok(0)
}

fn sys_arch_prctl(code: u64, address: u64) -> Result<i64, Errno> {
    match code {
        ARCH_SET_FS => {
            if address >= USER_TOP {
                return Err(EINVAL);
            }
            scheduler::set_current_fs_base(address);
            syscall::write_fs_base(address);
            Ok(0)
        }
        ARCH_GET_FS => {
            let base = scheduler::current_fs_base();
            process::copy_to_user(address, &base.to_le_bytes()).ok_or(EFAULT)?;
            Ok(0)
        }
        _ => Err(EINVAL),
    }
}

/// `iovec` dizisini okur: (taban, uzunluk) çiftleri.
fn read_iovecs(iov: u64, count: u64) -> Result<Vec<(u64, u64)>, Errno> {
    if count > 64 {
        return Err(EINVAL);
    }
    let mut vectors = Vec::new();
    for index in 0..count {
        let base = read_u64(iov + index * 16)?;
        let length = read_u64(iov + index * 16 + 8)?;
        vectors.push((base, length));
    }
    Ok(vectors)
}

fn sys_writev(fd: u64, iov: u64, count: u64) -> Result<i64, Errno> {
    let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
    let mut total = 0;
    for (base, length) in read_iovecs(iov, count)? {
        let data = process::copy_from_user(base, length).ok_or(EFAULT)?;
        let written = handle.write(&data)?;
        total += written as i64;
        if written < data.len() {
            break;
        }
    }
    Ok(total)
}

fn sys_readv(fd: u64, iov: u64, count: u64) -> Result<i64, Errno> {
    let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
    let mut total = 0;
    for (base, length) in read_iovecs(iov, count)? {
        let mut data = alloc::vec![0u8; length.min(64 * 1024) as usize];
        let count = handle.read(&mut data)?;
        process::copy_to_user(base, &data[..count]).ok_or(EFAULT)?;
        total += count as i64;
        if (count as u64) < length {
            break;
        }
    }
    Ok(total)
}

fn sys_ioctl(fd: u64, request: u64, argument: u64) -> Result<i64, Errno> {
    let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
    let request = u64::from(request as u32);
    if !handle.is_tty() {
        return Err(ENOTTY);
    }
    let input_size = match request {
        TCSETS | TCSETSW | TCSETSF => 36,
        TIOCSWINSZ => 8,
        TIOCSPGRP | TIOCSPTLCK => 4,
        TCGETS | TIOCGPGRP | TIOCGWINSZ | FIONREAD | TIOCGPTN => 0,
        _ => 0,
    };
    if !matches!(
        request,
        TCGETS
            | TCSETS
            | TCSETSW
            | TCSETSF
            | TIOCSPGRP
            | TIOCGPGRP
            | TIOCGWINSZ
            | TIOCSWINSZ
            | FIONREAD
            | TIOCGPTN
            | TIOCSPTLCK
    ) {
        return Err(ENOTTY);
    }
    let input = if input_size == 0 {
        None
    } else {
        Some(process::copy_from_user(argument, input_size).ok_or(EFAULT)?)
    };
    let output = handle.ioctl(request, input.as_deref())?;
    if let Some(output) = output {
        process::copy_to_user(argument, &output).ok_or(EFAULT)?;
    }
    Ok(0)
}

fn sys_uname(buffer: u64) -> Result<i64, Errno> {
    let mut data = [0u8; 65 * 6];
    for (index, text) in ["RustOS", "rustos", "0.1", "m8", "x86_64", ""]
        .iter()
        .enumerate()
    {
        data[index * 65..index * 65 + text.len()].copy_from_slice(text.as_bytes());
    }
    process::copy_to_user(buffer, &data).ok_or(EFAULT)?;
    Ok(0)
}

fn uptime() -> (u64, u64) {
    let ticks = pit::ticks();
    (
        ticks / TICKS_PER_SECOND,
        (ticks % TICKS_PER_SECOND) * (1_000_000_000 / TICKS_PER_SECOND),
    )
}

fn sys_clock_gettime(clock: u64, timespec: u64) -> Result<i64, Errno> {
    // CLOCK_REALTIME (0): RTC'den kurulan duvar saati; diğerleri (MONOTONIC...) açılıştan beri geçen süre.
    let (seconds, nanoseconds) = if clock == 0 {
        crate::time::now_with_nanos()
    } else {
        uptime()
    };
    let mut data = [0u8; 16];
    data[..8].copy_from_slice(&seconds.to_le_bytes());
    data[8..].copy_from_slice(&nanoseconds.to_le_bytes());
    process::copy_to_user(timespec, &data).ok_or(EFAULT)?;
    Ok(0)
}

fn sys_gettimeofday(timeval: u64) -> Result<i64, Errno> {
    if timeval == 0 {
        return Ok(0);
    }
    let (seconds, nanoseconds) = crate::time::now_with_nanos();
    let mut data = [0u8; 16];
    data[..8].copy_from_slice(&seconds.to_le_bytes());
    data[8..].copy_from_slice(&(nanoseconds / 1000).to_le_bytes());
    process::copy_to_user(timeval, &data).ok_or(EFAULT)?;
    Ok(0)
}

fn sys_nanosleep(request: u64) -> Result<i64, Errno> {
    let seconds = read_u64(request)?;
    let nanoseconds = read_u64(request + 8)?;
    let tick_nanoseconds = 1_000_000_000 / TICKS_PER_SECOND;
    let ticks = seconds.saturating_mul(TICKS_PER_SECOND) + nanoseconds.div_ceil(tick_nanoseconds);
    scheduler::sleep(ticks);
    if scheduler::has_pending_signal() {
        return Err(crate::syscall::EINTR);
    }
    Ok(0)
}

fn sys_fcntl(fd: u64, command: u64, argument: u64) -> Result<i64, Errno> {
    let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
    match command {
        F_GETFD | F_SETFD => Ok(0),
        F_SETFL => {
            let mask = crate::files::O_NONBLOCK | 0o2000;
            handle.set_status_flags((handle.status_flags() & !mask) | (argument & mask))?;
            Ok(0)
        }
        F_GETFL => Ok(handle.status_flags() as i64),
        F_DUPFD | F_DUPFD_CLOEXEC => scheduler::fd_insert(handle).map(|new| new as i64),
        _ => Err(EINVAL),
    }
}

fn sys_dup(fd: u64) -> Result<i64, Errno> {
    let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
    scheduler::fd_insert(handle).map(|new| new as i64)
}

fn sys_access(path_ptr: u64) -> Result<i64, Errno> {
    let path = process::copy_cstr_from_user(path_ptr).ok_or(EFAULT)?;
    vfs::resolve(&scheduler::absolute_path(&path))?;
    Ok(0)
}

fn sys_getrandom(buffer: u64, length: u64) -> Result<i64, Errno> {
    let length = length.min(256) as usize;
    let mut state = pit::ticks().wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut data = alloc::vec![0u8; length];
    for byte in data.iter_mut() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        *byte = state as u8;
    }
    process::copy_to_user(buffer, &data).ok_or(EFAULT)?;
    Ok(length as i64)
}

fn sys_getdents64(fd: u64, buffer: u64, length: u64) -> Result<i64, Errno> {
    let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
    let data = handle.getdents(length as usize)?;
    process::copy_to_user(buffer, &data).ok_or(EFAULT)?;
    Ok(data.len() as i64)
}

/// Ana tabloda olmayan Linux çağrıları. `None`: bilinmiyor (çağıran `ENOSYS` döndürür).
pub fn handle(frame: &mut SyscallFrame) -> i64 {
    let (a, b, c, d, e, f) = (
        frame.rdi, frame.rsi, frame.rdx, frame.r10, frame.r8, frame.r9,
    );
    match frame.rax {
        SYS_MMAP => result(sys_mmap(a, b, c, d, e, f)),
        SYS_MUNMAP => result(sys_munmap(a, b)),
        SYS_MPROTECT => result(sys_mprotect(a, b, c)),
        SYS_BRK => sys_brk(a),
        SYS_MREMAP => ENOMEM, // musl realloc bu durumda kopyalayarak devam eder
        // Sahiplik/izin kavramı yok: chmod/chown kabul edilir ve yok sayılır. Sabit/sembolik bağ yok: EPERM (bağ desteklemeyen dosya sistemleri gibi).
        SYS_MADVISE | SYS_SIGALTSTACK | SYS_CHMOD | SYS_FCHMOD | SYS_CHOWN | SYS_FCHOWN
        | SYS_LCHOWN | SYS_FCHOWNAT => 0,
        SYS_LINK | SYS_SYMLINK => crate::syscall::EPERM,
        SYS_RT_SIGACTION => crate::signal::sys_rt_sigaction(a, b, c, d),
        SYS_RT_SIGPROCMASK => crate::signal::sys_rt_sigprocmask(a, b, c, d),
        SYS_RT_SIGRETURN => crate::signal::sys_sigreturn(frame),
        SYS_POLL => result(crate::poll::sys_poll(a, b, c)),
        SYS_PPOLL => result(crate::poll::sys_ppoll(a, b, c, d)),
        SYS_SELECT => result(crate::poll::sys_select(a, b, c, d, e)),
        SYS_PSELECT6 => result(crate::poll::sys_pselect6(a, b, c, d, e)),
        SYS_EPOLL_CREATE => result(crate::poll::sys_epoll_create(a)),
        SYS_EPOLL_CREATE1 => result(crate::poll::sys_epoll_create1(a)),
        SYS_EPOLL_CTL => result(crate::poll::sys_epoll_ctl(a, b, c, d)),
        SYS_EPOLL_WAIT => result(crate::poll::sys_epoll_wait(a, b, c, d)),
        SYS_EPOLL_PWAIT => result(crate::poll::sys_epoll_pwait(a, b, c, d, e, f)),
        SYS_PAUSE => crate::signal::sys_pause(),
        SYS_RT_SIGSUSPEND => crate::signal::sys_rt_sigsuspend(a, b),
        SYS_ALARM => crate::signal::sys_alarm(a),
        SYS_SETITIMER => crate::signal::sys_setitimer(a, b, c),
        SYS_TKILL => result(sys_tkill(a as i64, b as i64)),
        SYS_TGKILL => result(sys_tgkill(a as i64, b as i64, c as i64)),
        SYS_ARCH_PRCTL => result(sys_arch_prctl(a, b)),
        SYS_KILL => result(sys_kill(a as i64, b as i64)),
        SYS_SETPGID => result(scheduler::set_pgid(a, b).map(|()| 0)),
        SYS_GETPGRP => scheduler::current_pgid() as i64,
        SYS_GETPGID => result(scheduler::pgid(a).map(|pgid| pgid as i64)),
        SYS_MEMINFO => pmm::free_frames() as i64,
        SYS_SOCKET => sysnet::sys_socket(a, b),
        SYS_SOCKETPAIR => sysnet::sys_socketpair(a, b, c, d),
        SYS_SENDTO => sysnet::sys_sendto(a, b, c, e, f),
        SYS_RECVFROM => sysnet::sys_recvfrom(a, b, c, e, f),
        SYS_BIND => sysnet::sys_bind(a, b, c),
        SYS_CONNECT => sysnet::sys_connect(a, b, c),
        SYS_LISTEN => sysnet::sys_listen(a, b),
        SYS_ACCEPT | SYS_ACCEPT4 => sysnet::sys_accept(a, b, c),
        SYS_SHUTDOWN => sysnet::sys_shutdown(a, b),
        SYS_SETSOCKOPT => sysnet::sys_setsockopt(a, b, c, d, e), // SO_RCVTIMEO dışındakiler yok sayılır
        SYS_PING => sysnet::sys_ping(a, b),
        SYS_NETINFO => sysnet::sys_netinfo(a),
        SYS_NETDROP => sysnet::sys_netdrop(a, b),
        SYS_DISKSTAT => sysfile::sys_diskstat(a, b),
        SYS_KSTACK_TEST => crate::kstack::overflow_test(a) as i64,
        SYS_NETIRQ => sysnet::sys_netirq(a),
        SYS_TCPSTATS => sysnet::sys_tcpstats(a),
        SYS_DNSCACHE => sysnet::sys_dnscache(a, b),
        SYS_DISKIRQ => crate::blockdev::interrupt_count() as i64,
        SYS_DIRTY => crate::ext2::dirty_blocks() as i64,
        SYS_SYNC => sysfile::sys_sync(),
        SYS_SYNCFS => sysfile::sys_fsync(a),
        SYS_CPUINFO => {
            let (total, online, heartbeat, ap_ticks) = crate::smp::status();
            let mut data = [0u8; 32];
            data[..8].copy_from_slice(&(total as u64).to_le_bytes());
            data[8..16].copy_from_slice(&(online as u64).to_le_bytes());
            data[16..24].copy_from_slice(&heartbeat.to_le_bytes());
            data[24..32].copy_from_slice(&ap_ticks.to_le_bytes());
            if process::copy_to_user(a, &data).is_none() {
                EFAULT
            } else {
                0
            }
        }
        SYS_TCSETPGRP => {
            tty::set_foreground(a);
            0
        }
        SYS_GETCPU => {
            let cpu_id = crate::smp::current_cpu_id() as u32;
            if a != 0 && process::copy_to_user(a, &cpu_id.to_le_bytes()).is_none() {
                return EFAULT;
            }
            if b != 0 {
                let node: u32 = 0;
                if process::copy_to_user(b, &node.to_le_bytes()).is_none() {
                    return EFAULT;
                }
            }
            0
        }
        SYS_SET_TID_ADDRESS => {
            scheduler::set_clear_child_tid(a);
            scheduler::current_id() as i64
        }
        SYS_GETTID => scheduler::current_id() as i64,
        SYS_GETPPID => scheduler::current_parent_pid() as i64,
        SYS_SET_ROBUST_LIST => 0,
        SYS_GETUID | SYS_GETGID | SYS_GETEUID | SYS_GETEGID => 0,
        SYS_UMASK => 0o22,
        SYS_EXIT_GROUP => scheduler::exit_process(a as i32),
        SYS_IOCTL => result(sys_ioctl(a, b, c)),
        SYS_READV => result(sys_readv(a, b, c)),
        SYS_WRITEV => result(sys_writev(a, b, c)),
        SYS_UNAME => result(sys_uname(a)),
        SYS_CLOCK_GETTIME => result(sys_clock_gettime(a, b)),
        SYS_GETTIMEOFDAY => result(sys_gettimeofday(a)),
        SYS_TIME => {
            let seconds = crate::time::now();
            if a != 0 && process::copy_to_user(a, &seconds.to_le_bytes()).is_none() {
                return EFAULT;
            }
            seconds as i64
        }
        SYS_NANOSLEEP => result(sys_nanosleep(a)),
        SYS_SCHED_YIELD => {
            scheduler::yield_current();
            0
        }
        SYS_FUTEX => crate::futex::sys_futex(a, b, c, d, e, f),
        SYS_FCNTL => result(sys_fcntl(a, b, c)),
        SYS_DUP => result(sys_dup(a)),
        SYS_DUP3 => sysfile::sys_dup2(a, b),
        SYS_ACCESS => result(sys_access(a)),
        SYS_READLINK => sysfile::sys_readlink(a, b, c),
        SYS_READLINKAT => sysfile::sys_readlink(b, c, d),
        SYS_GETRANDOM => result(sys_getrandom(a, b)),
        SYS_GETDENTS64 => result(sys_getdents64(a, b, c)),
        SYS_OPENAT => sysfile::sys_open(b, c),
        SYS_PIPE2 => sysfile::sys_pipe(a),
        SYS_RENAME => sysfile::sys_rename(a, b),
        SYS_TRUNCATE => sysfile::sys_truncate(a, b),
        SYS_FTRUNCATE => sysfile::sys_ftruncate(a, b),
        SYS_FSYNC | SYS_FDATASYNC => sysfile::sys_fsync(a),
        SYS_UTIMENSAT => sysfile::sys_utimensat(a, b, c, d),
        SYS_LSTAT => sysfile::sys_lstat(a, b),
        SYS_NEWFSTATAT => {
            if d & AT_EMPTY_PATH != 0
                && process::copy_cstr_from_user(b).is_some_and(|path| path.is_empty())
            {
                return sysfile::sys_fstat(a, c);
            }
            if d & AT_SYMLINK_NOFOLLOW != 0 {
                sysfile::sys_lstat(b, c)
            } else {
                sysfile::sys_stat(b, c)
            }
        }
        // musl `fork()` = clone(SIGCHLD); pthreads için `CLONE_VM | CLONE_THREAD` de desteklenir.
        SYS_CLONE if a & !SIGCHLD_ONLY_MASK == 0 => process::fork(frame),
        SYS_CLONE => process::clone_thread(frame, a, b, c, d, e),
        SYS_VFORK => process::fork(frame),
        number => {
            // Hangi çağrının eksik olduğunu görmek için günlüğe yazılır.
            crate::println!(
                "[ENOSYS] bilinmeyen sistem cagrisi {} (surec {})",
                number,
                scheduler::current_id()
            );
            ENOSYS
        }
    }
}
