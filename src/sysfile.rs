use alloc::string::String;
use alloc::sync::Arc;

use crate::files::FileHandle;
use crate::syscall::{EBADF, EFAULT, EINVAL, ENAMETOOLONG, ENOTDIR, ERANGE};
use crate::vfs::{self, Kind, OpenOptions};
use crate::{pipe, process, scheduler};

const O_WRONLY: u64 = 1;
const O_RDWR: u64 = 2;
const O_CREAT: u64 = 0o100;
const O_TRUNC: u64 = 0o1000;
const O_APPEND: u64 = 0o2000;

const MAX_IO: u64 = 64 * 1024;

const S_IFREG: u32 = 0o100_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFCHR: u32 = 0o020_000;
const S_IFIFO: u32 = 0o010_000;
const S_IFLNK: u32 = 0o120_000;

/// Linux x86_64 `struct stat` (144 bayt). Yalnızca mod, bağ sayısı, boyut ve blok bilgisi anlamlıdır;
/// sahiplik ve zaman damgaları sıfır.
fn encode_stat(stat: vfs::Stat) -> [u8; 144] {
    let mode = match stat.kind {
        Kind::File => S_IFREG | 0o755,
        Kind::Dir => S_IFDIR | 0o755,
        Kind::Char => S_IFCHR | 0o620,
        Kind::Fifo => S_IFIFO | 0o600,
        Kind::Symlink => S_IFLNK | 0o777,
    };
    let mut bytes = [0u8; 144];
    bytes[0..8].copy_from_slice(&stat.dev.to_le_bytes()); // st_dev
    bytes[8..16].copy_from_slice(&stat.ino.to_le_bytes()); // st_ino
    bytes[16..24].copy_from_slice(&1u64.to_le_bytes()); // st_nlink
    bytes[24..28].copy_from_slice(&mode.to_le_bytes()); // st_mode
    bytes[48..56].copy_from_slice(&stat.size.to_le_bytes()); // st_size
    bytes[56..64].copy_from_slice(&4096u64.to_le_bytes()); // st_blksize
    for offset in [72, 88, 104] {
        bytes[offset..offset + 8].copy_from_slice(&stat.mtime.to_le_bytes()); // st_atim, st_mtim, st_ctim (saniye)
    }
    bytes[64..72].copy_from_slice(&stat.size.div_ceil(512).to_le_bytes()); // st_blocks
    bytes
}

fn result(value: Result<i64, i64>) -> i64 {
    value.unwrap_or_else(|error| error)
}

/// Kullanıcıdan gelen yolu okur ve çalışma dizinine göre mutlak yapar.
fn user_path(ptr: u64) -> Result<String, i64> {
    let path = process::copy_cstr_from_user(ptr).ok_or(EFAULT)?;
    Ok(scheduler::absolute_path(&path))
}

/// `pipe(fds)`: iki 32 bitlik tanımlayıcıyı (okuma, yazma) kullanıcı dizisine yazar.
pub fn sys_pipe(fds_ptr: u64) -> i64 {
    result((|| {
        let (reader, writer) = pipe::create();
        let read_fd = scheduler::fd_insert(reader)?;
        let write_fd = match scheduler::fd_insert(writer) {
            Ok(fd) => fd,
            Err(error) => {
                drop(scheduler::fd_close(read_fd));
                return Err(error);
            }
        };
        let mut bytes = [0u8; 8];
        bytes[..4].copy_from_slice(&(read_fd as u32).to_le_bytes());
        bytes[4..].copy_from_slice(&(write_fd as u32).to_le_bytes());
        if process::copy_to_user(fds_ptr, &bytes).is_none() {
            drop(scheduler::fd_close(read_fd));
            drop(scheduler::fd_close(write_fd));
            return Err(EFAULT);
        }
        Ok(0)
    })())
}

/// Çalışma dizinini NUL ile biten dizge olarak yazar; NUL dahil uzunluğu döndürür (Linux gibi).
pub fn sys_getcwd(buffer: u64, length: u64) -> i64 {
    result((|| {
        let mut cwd = scheduler::current_cwd().into_bytes();
        cwd.push(0);
        if cwd.len() as u64 > length {
            return Err(ERANGE);
        }
        process::copy_to_user(buffer, &cwd).ok_or(EFAULT)?;
        Ok(cwd.len() as i64)
    })())
}

pub fn sys_chdir(path_ptr: u64) -> i64 {
    result((|| {
        let path = user_path(path_ptr)?;
        let stat = vfs::stat(&path)?;
        if stat.kind != Kind::Dir {
            return Err(ENOTDIR);
        }
        scheduler::set_cwd(vfs::canonical(&path)?);
        Ok(0)
    })())
}

fn open_path(path: &str, flags: u64) -> Result<i64, i64> {
    let access = flags & 3;
    let writable = access == O_WRONLY || access == O_RDWR;
    let readable = access != O_WRONLY;
    let options = OpenOptions {
        create: flags & O_CREAT != 0,
        truncate: flags & O_TRUNC != 0,
        write: writable,
    };
    let resolved = vfs::open(path, &options)?;
    let handle = match resolved.fs.open_handle(resolved.inode, flags)? {
        Some(handle) => handle,
        None => Arc::new(FileHandle::new(
            resolved,
            readable,
            writable,
            flags & O_APPEND != 0,
            flags,
        )),
    };
    handle.set_status_flags(flags & (3 | O_APPEND | crate::files::O_NONBLOCK))?;
    scheduler::fd_insert(handle).map(|fd| fd as i64)
}

/// `open` ve Linux `openat` aynı yol çözümleme ve Handle oluşturma yolunu kullanır.
pub fn sys_open(path_ptr: u64, flags: u64) -> i64 {
    result((|| {
        let path = user_path(path_ptr)?;
        open_path(&path, flags)
    })())
}

pub fn sys_close(fd: u64) -> i64 {
    match scheduler::fd_close(fd as usize) {
        Ok(handle) => {
            drop(handle);
            0
        }
        Err(error) => error,
    }
}

pub fn sys_read(fd: u64, buffer: u64, length: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        let mut data = alloc::vec![0u8; length.min(MAX_IO) as usize];
        let count = handle.read(&mut data)?;
        process::copy_to_user(buffer, &data[..count]).ok_or(EFAULT)?;
        Ok(count as i64)
    })())
}

pub fn sys_write(fd: u64, buffer: u64, length: u64) -> i64 {
    result((|| {
        if length > MAX_IO {
            return Err(EINVAL);
        }
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        let data = process::copy_from_user(buffer, length).ok_or(EFAULT)?;
        handle.write(&data).map(|count| count as i64)
    })())
}

pub fn sys_lseek(fd: u64, offset: u64, whence: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        handle
            .seek(offset as i64, whence as u32)
            .map(|position| position as i64)
    })())
}

pub fn sys_fstat(fd: u64, stat_ptr: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        let stat = handle.stat()?;
        process::copy_to_user(stat_ptr, &encode_stat(stat)).ok_or(EFAULT)?;
        Ok(0)
    })())
}

pub fn sys_stat(path_ptr: u64, stat_ptr: u64) -> i64 {
    result((|| {
        let path = user_path(path_ptr)?;
        let stat = vfs::stat(&path)?;
        process::copy_to_user(stat_ptr, &encode_stat(stat)).ok_or(EFAULT)?;
        Ok(0)
    })())
}

pub fn sys_lstat(path_ptr: u64, stat_ptr: u64) -> i64 {
    result((|| {
        let path = user_path(path_ptr)?;
        let stat = vfs::lstat(&path)?;
        process::copy_to_user(stat_ptr, &encode_stat(stat)).ok_or(EFAULT)?;
        Ok(0)
    })())
}

pub fn sys_readlink(path_ptr: u64, buffer: u64, size: u64) -> i64 {
    result((|| {
        let path = user_path(path_ptr)?;
        let target = vfs::readlink(&path)?;
        let bytes = target.as_bytes();
        let count = bytes.len().min(size as usize);
        process::copy_to_user(buffer, &bytes[..count]).ok_or(EFAULT)?;
        Ok(count as i64)
    })())
}

pub fn sys_dup2(old: u64, new: u64) -> i64 {
    match scheduler::fd_dup2(old as usize, new as usize) {
        Ok(()) => new as i64,
        Err(error) => error,
    }
}

pub fn sys_mkdir(path_ptr: u64) -> i64 {
    result((|| {
        let path = user_path(path_ptr)?;
        vfs::mkdir(&path)?;
        Ok(0)
    })())
}

pub fn sys_unlink(path_ptr: u64) -> i64 {
    result((|| {
        let path = user_path(path_ptr)?;
        vfs::unlink(&path)?;
        Ok(0)
    })())
}

/// Dizin tanımlayıcısındaki `index`. girişin adını `buffer`'a yazar (NUL'suz) ve uzunluğunu döndürür.
/// Dizin bittiyse 0 döner.
pub fn sys_readdir(fd: u64, index: u64, buffer: u64, length: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        match handle.readdir(index as usize)? {
            Some(name) => {
                if name.len() as u64 > length {
                    return Err(ENAMETOOLONG);
                }
                process::copy_to_user(buffer, name.as_bytes()).ok_or(EFAULT)?;
                Ok(name.len() as i64)
            }
            None => Ok(0),
        }
    })())
}

pub fn sys_rename(old_ptr: u64, new_ptr: u64) -> i64 {
    result((|| {
        let old = user_path(old_ptr)?;
        let new = user_path(new_ptr)?;
        vfs::rename(&old, &new)?;
        Ok(0)
    })())
}

pub fn sys_truncate(path_ptr: u64, size: u64) -> i64 {
    result((|| {
        let path = user_path(path_ptr)?;
        vfs::set_size(&path, size)?;
        Ok(0)
    })())
}

pub fn sys_ftruncate(fd: u64, size: u64) -> i64 {
    result((|| {
        let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
        handle.set_size(size)?;
        Ok(0)
    })())
}

/// `fsync`/`fdatasync`: ext2 her değişikliği anında diske yazdığı için yapılacak bir şey yok; yalnızca tanımlayıcı denetlenir.
pub fn sys_fsync(fd: u64) -> i64 {
    match scheduler::current_fd(fd as usize) {
        Some(handle) => handle.sync().map(|()| 0).unwrap_or_else(|error| error),
        None => EBADF,
    }
}

/// `sync()`: bağlı tüm dosya sistemlerinin bekleyen yazmalarını diske iter.
pub fn sys_sync() -> i64 {
    vfs::sync_all().map(|()| 0).unwrap_or_else(|error| error)
}

const AT_FDCWD: i64 = -100;
const UTIME_NOW: u64 = 0x3FFF_FFFF;
const UTIME_OMIT: u64 = 0x3FFF_FFFE;

/// `utimensat(dirfd, yol, times[2], bayraklar)`: yalnızca değişiklik zamanı (times[1]) ayarlanır. `yol` boşsa `dirfd`
/// bir açık dosyadır (futimens). `times` boşsa şimdiki zaman; `UTIME_NOW`/`UTIME_OMIT` desteklenir.
pub fn sys_utimensat(dirfd: u64, path_ptr: u64, times_ptr: u64, _flags: u64) -> i64 {
    result((|| {
        let mut seconds = Some(crate::time::now());
        if times_ptr != 0 {
            let bytes = process::copy_from_user(times_ptr, 32).ok_or(EFAULT)?;
            let tv_sec = u64::from_le_bytes(bytes[16..24].try_into().unwrap());
            let tv_nsec = u64::from_le_bytes(bytes[24..32].try_into().unwrap());
            seconds = match tv_nsec {
                UTIME_NOW => seconds,
                UTIME_OMIT => None,
                _ => Some(tv_sec),
            };
        }
        if path_ptr == 0 {
            let handle = scheduler::current_fd(dirfd as usize).ok_or(EBADF)?;
            if let Some(seconds) = seconds {
                handle.set_mtime(seconds)?;
            }
            return Ok(0);
        }
        if dirfd as i64 != AT_FDCWD {
            return Err(EINVAL); // dizin tanımlayıcısına göreli yollar desteklenmiyor
        }
        let path = user_path(path_ptr)?;
        match seconds {
            Some(seconds) => vfs::set_mtime(&path, seconds)?,
            None => {
                vfs::stat(&path)?; // yalnızca varlık denetimi
            }
        }
        Ok(0)
    })())
}

/// Bu OS'a özgü `diskstat(komut, tampon)`: disk istek sayaçları ve ext2 blok önbelleği denetimi (testler/ölçüm için).
/// Komutlar: 0 yalnızca oku, 1 sayaçları sıfırla, 2 önbelleği kapat, 3 aç, 4 içeriğini boşalt. `tampon` boş değilse
/// 32 bayt yazılır: disk okuma isteği, disk yazma isteği, önbellek isabeti, önbellek ıskalaması (u64, sıfırlamadan önceki değerler).
pub fn sys_diskstat(command: u64, buffer: u64) -> i64 {
    result((|| {
        let (reads, writes) = crate::blockdev::request_counts();
        let (hits, misses) = crate::ext2::cache_stats();
        match command {
            0 => {}
            1 => {
                crate::blockdev::reset_request_counts();
                crate::ext2::reset_cache_stats();
            }
            2 => {
                vfs::sync_all()?; // kirli veri önbellek kapanmadan diske
                crate::ext2::set_cache_enabled(false);
            }
            3 => crate::ext2::set_cache_enabled(true),
            4 => {
                vfs::sync_all()?;
                crate::ext2::clear_cache();
            }
            5 => crate::blockdev::set_force_polling(true),
            6 => crate::blockdev::set_force_polling(false),
            7 => {
                vfs::sync_all()?;
                crate::ext2::set_write_back(false); // yazma-geçişli kip
            }
            8 => crate::ext2::set_write_back(true),
            9 => vfs::sync_all()?,
            _ => return Err(EINVAL),
        }
        if buffer != 0 {
            let mut data = [0u8; 32];
            for (index, value) in [reads, writes, hits, misses].iter().enumerate() {
                data[index * 8..index * 8 + 8].copy_from_slice(&value.to_le_bytes());
            }
            process::copy_to_user(buffer, &data).ok_or(EFAULT)?;
        }
        Ok(0)
    })())
}
