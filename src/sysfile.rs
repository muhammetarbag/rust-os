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

/// Kullanıcıya dönen `stat` sonucu. `kind`: 1 = dosya, 2 = dizin.
#[repr(C)]
struct UserStat {
    size: u64,
    kind: u64,
}

fn encode_stat(stat: vfs::Stat) -> [u8; 16] {
    let user = UserStat {
        size: stat.size,
        kind: if stat.kind == Kind::Dir { 2 } else { 1 },
    };
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&user.size.to_le_bytes());
    bytes[8..].copy_from_slice(&user.kind.to_le_bytes());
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

pub fn sys_open(path_ptr: u64, flags: u64) -> i64 {
    result((|| {
        let path = user_path(path_ptr)?;
        let access = flags & 3;
        let writable = access == O_WRONLY || access == O_RDWR;
        let readable = access != O_WRONLY;
        let options = OpenOptions {
            create: flags & O_CREAT != 0,
            truncate: flags & O_TRUNC != 0,
            write: writable,
        };
        let resolved = vfs::open(&path, &options)?;
        let handle = Arc::new(FileHandle::new(resolved, readable, writable, flags & O_APPEND != 0));
        scheduler::fd_insert(handle).map(|fd| fd as i64)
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
        handle.seek(offset as i64, whence as u32).map(|position| position as i64)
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
