//! `poll`, `ppoll`, `select`, `pselect6`.
//!
//! Her `Handle` anlık hazır olma durumunu `poll_mask` ile bildirir. Beklemek için tek bir genel "üretim sayacı" vardır:
//! hazır olma durumunu değiştirebilecek her yer (boru, TTY, soketler) durumu değiştirdikten SONRA `notify()` çağırır;
//! `notify` sayacı artırır ve bekleyen görevleri uyandırır. Bekleyen, sayacı OKUR, tanımlayıcıları tarar, hiçbiri hazır
//! değilse `sleep_unless(sayaç değişti mi)` ile uyur. Sayaç okunduktan sonra gelen her olay ya taramada görülür ya da
//! sayacı değiştirir (kesmeler kapalıyken denetlenir), yani uyandırma kaybolmaz. Basit ve doğru; ince taneli kuyruk
//! (tanımlayıcı başına) yok, her olay tüm bekleyenleri uyandırır ve onlar yeniden tarar.
//!
//! Sınırlar: `ppoll`/`pselect6` sinyal maskesi parametresi yok sayılır; zaman aşımı çözünürlüğü 10 ms (bir vuruş);
//! `select` kalan süreyi geri yazmaz; `epoll` yok.

use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::files::Handle;
use crate::sync::SpinLock;
use crate::syscall::{EBADF, EEXIST, EFAULT, EINTR, EINVAL, ELOOP, ENOENT};
use crate::vfs::{Errno, Kind, Stat};
use crate::{pit, process, scheduler};

pub const POLLIN: u32 = 0x1;
pub const POLLPRI: u32 = 0x2;
pub const POLLOUT: u32 = 0x4;
pub const POLLERR: u32 = 0x8;
pub const POLLHUP: u32 = 0x10;
pub const POLLNVAL: u32 = 0x20;

const TICKS_PER_SECOND: u64 = 100;
const MAX_FDS: usize = 1024;
/// Sonsuz bekleme için uyku süresi (vuruş); sayaç değişince ya da sinyalle zaten erken uyanılır.
const FOREVER: u64 = 1 << 40;
const EPOLL_CLOEXEC: u64 = 0o2000000;
const EPOLL_CTL_ADD: u64 = 1;
const EPOLL_CTL_DEL: u64 = 2;
const EPOLL_CTL_MOD: u64 = 3;
const EPOLL_ET: u32 = 1 << 31;
const EPOLL_ONESHOT: u32 = 1 << 30;
const EPOLL_EXCLUSIVE: u32 = 1 << 28;
const EPOLL_MAX_DEPTH: usize = 4;

static GENERATION: AtomicU64 = AtomicU64::new(0);
static WAITERS: SpinLock<Vec<u64>> = SpinLock::new(Vec::new());
static WAITER_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Bir tanımlayıcının hazır olma durumu değişmiş olabilir: bekleyen `poll`/`select`'leri uyandırır. Durum DEĞİŞTİRİLDİKTEN
/// sonra, hiçbir kilit tutulmadan çağrılır (kesme bağlamından da çağrılabilir).
pub fn notify() {
    GENERATION.fetch_add(1, Ordering::AcqRel);
    if WAITER_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    for &id in WAITERS.lock().iter() {
        scheduler::wake_sleeping(id);
    }
}

/// Bekleyenler listesine kayıt; düşünce kaydı siler.
struct Registration(u64);

impl Registration {
    fn new() -> Self {
        let id = scheduler::current_id();
        WAITERS.lock().push(id);
        WAITER_COUNT.fetch_add(1, Ordering::AcqRel);
        Self(id)
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        WAITERS.lock().retain(|&id| id != self.0);
        WAITER_COUNT.fetch_sub(1, Ordering::AcqRel);
    }
}

pub struct Entry {
    pub fd: i32,
    pub events: u32,
    pub revents: u32,
}

/// Tanımlayıcıları bir kez tarar; hazır (revents != 0) olanların sayısını döndürür.
fn scan(entries: &mut [Entry]) -> usize {
    let mut ready = 0;
    for entry in entries.iter_mut() {
        entry.revents = 0;
        if entry.fd < 0 {
            continue;
        }
        match scheduler::current_fd(entry.fd as usize) {
            None => entry.revents = POLLNVAL,
            Some(handle) => entry.revents = handle.poll_mask() & (entry.events | POLLERR | POLLHUP),
        }
        if entry.revents != 0 {
            ready += 1;
        }
    }
    ready
}

/// `timeout`: `None` sonsuz, `Some(vuruş)` en çok o kadar (0 = yalnızca tara). Hazır sayısı döner; 0 = zaman aşımı.
pub fn wait(entries: &mut [Entry], timeout: Option<u64>) -> Result<usize, Errno> {
    let deadline = timeout.map(|ticks| pit::ticks().saturating_add(ticks));
    let _registration = Registration::new();
    loop {
        let generation = GENERATION.load(Ordering::Acquire);
        let ready = scan(entries);
        if ready > 0 {
            return Ok(ready);
        }
        if scheduler::has_pending_signal() {
            return Err(EINTR);
        }
        let remaining = match deadline {
            None => FOREVER,
            Some(deadline) => {
                let now = pit::ticks();
                if now >= deadline {
                    return Ok(0);
                }
                deadline - now
            }
        };
        scheduler::sleep_unless(remaining, || GENERATION.load(Ordering::Acquire) != generation);
    }
}

fn ticks_from_ms(milliseconds: i64) -> Option<u64> {
    if milliseconds < 0 {
        None
    } else {
        Some((milliseconds as u64).saturating_mul(TICKS_PER_SECOND).div_ceil(1000))
    }
}

/// Kullanıcıdaki `timespec`/`timeval` (iki u64) → vuruş. Gösterici 0 ise sonsuz. `nanos_per_unit`: ns için 1, µs için 1000.
fn read_timeout(pointer: u64, nanos_per_unit: u64) -> Result<Option<u64>, Errno> {
    if pointer == 0 {
        return Ok(None);
    }
    let bytes = process::copy_from_user(pointer, 16).ok_or(EFAULT)?;
    let seconds = u64::from_le_bytes(bytes[..8].try_into().unwrap());
    let fraction = u64::from_le_bytes(bytes[8..].try_into().unwrap());
    if seconds > i64::MAX as u64 || fraction > 1_000_000_000 {
        return Err(EINVAL);
    }
    let nanoseconds = fraction.saturating_mul(nanos_per_unit);
    let tick_nanoseconds = 1_000_000_000 / TICKS_PER_SECOND;
    Ok(Some(seconds.saturating_mul(TICKS_PER_SECOND).saturating_add(nanoseconds.div_ceil(tick_nanoseconds))))
}

/// `struct pollfd { int fd; short events; short revents; }` dizisi.
fn poll_common(fds: u64, count: u64, timeout: Option<u64>) -> Result<i64, Errno> {
    if count as usize > MAX_FDS {
        return Err(EINVAL);
    }
    let count = count as usize;
    let raw = if count == 0 { Vec::new() } else { process::copy_from_user(fds, (count * 8) as u64).ok_or(EFAULT)? };
    let mut entries: Vec<Entry> = raw
        .chunks_exact(8)
        .map(|chunk| Entry {
            fd: i32::from_le_bytes(chunk[..4].try_into().unwrap()),
            events: u16::from_le_bytes(chunk[4..6].try_into().unwrap()) as u32,
            revents: 0,
        })
        .collect();
    let ready = wait(&mut entries, timeout)?;
    let mut out = raw;
    for (chunk, entry) in out.chunks_exact_mut(8).zip(&entries) {
        chunk[6..8].copy_from_slice(&(entry.revents as u16).to_le_bytes());
    }
    if count > 0 {
        process::copy_to_user(fds, &out).ok_or(EFAULT)?;
    }
    Ok(ready as i64)
}

pub fn sys_poll(fds: u64, count: u64, timeout_ms: u64) -> Result<i64, Errno> {
    poll_common(fds, count, ticks_from_ms(timeout_ms as i32 as i64))
}

pub fn sys_ppoll(fds: u64, count: u64, timespec: u64, _sigmask: u64) -> Result<i64, Errno> {
    poll_common(fds, count, read_timeout(timespec, 1)?)
}

fn read_set(pointer: u64, bytes: usize) -> Result<Option<Vec<u8>>, Errno> {
    if pointer == 0 {
        return Ok(None);
    }
    Ok(Some(process::copy_from_user(pointer, bytes as u64).ok_or(EFAULT)?))
}

fn bit(set: &Option<Vec<u8>>, fd: usize) -> bool {
    set.as_ref().is_some_and(|bits| bits[fd / 8] & (1 << (fd % 8)) != 0)
}

fn select_common(nfds: u64, read: u64, write: u64, except: u64, timeout: Option<u64>) -> Result<i64, Errno> {
    if nfds as usize > MAX_FDS {
        return Err(EINVAL);
    }
    let nfds = nfds as usize;
    let bytes = nfds.div_ceil(64) * 8; // kümeler 64 bitlik sözcüklerle
    let (read_set_in, write_set_in, except_set_in) = (read_set(read, bytes)?, read_set(write, bytes)?, read_set(except, bytes)?);
    let mut entries = Vec::new();
    for fd in 0..nfds {
        let mut events = 0;
        if bit(&read_set_in, fd) {
            events |= POLLIN;
        }
        if bit(&write_set_in, fd) {
            events |= POLLOUT;
        }
        if bit(&except_set_in, fd) {
            events |= POLLPRI;
        }
        if events != 0 {
            entries.push(Entry { fd: fd as i32, events, revents: 0 });
        }
    }
    wait(&mut entries, timeout)?;
    let mut read_out = alloc::vec![0u8; bytes];
    let mut write_out = alloc::vec![0u8; bytes];
    let mut except_out = alloc::vec![0u8; bytes];
    let mut total = 0;
    for entry in &entries {
        let fd = entry.fd as usize;
        if entry.revents & POLLNVAL != 0 {
            return Err(EBADF);
        }
        if entry.events & POLLIN != 0 && entry.revents & (POLLIN | POLLHUP | POLLERR) != 0 {
            read_out[fd / 8] |= 1 << (fd % 8);
            total += 1;
        }
        if entry.events & POLLOUT != 0 && entry.revents & (POLLOUT | POLLERR) != 0 {
            write_out[fd / 8] |= 1 << (fd % 8);
            total += 1;
        }
        if entry.events & POLLPRI != 0 && entry.revents & POLLPRI != 0 {
            except_out[fd / 8] |= 1 << (fd % 8);
            total += 1;
        }
    }
    for (pointer, data) in [(read, &read_out), (write, &write_out), (except, &except_out)] {
        if pointer != 0 {
            process::copy_to_user(pointer, data).ok_or(EFAULT)?;
        }
    }
    Ok(total)
}

pub fn sys_select(nfds: u64, read: u64, write: u64, except: u64, timeval: u64) -> Result<i64, Errno> {
    select_common(nfds, read, write, except, read_timeout(timeval, 1000)?)
}

pub fn sys_pselect6(nfds: u64, read: u64, write: u64, except: u64, timespec: u64) -> Result<i64, Errno> {
    select_common(nfds, read, write, except, read_timeout(timespec, 1)?)
}

#[derive(Clone)]
struct EpollEntry {
    fd: i32,
    handle: Arc<dyn Handle>,
    events: u32,
    data: u64,
    edge: bool,
    oneshot: bool,
    disabled: bool,
    last_ready: u32,
    last_generation: u64,
}

#[derive(Clone, Copy)]
struct EpollEvent {
    events: u32,
    data: u64,
}

struct EpollState {
    entries: Vec<EpollEntry>,
}

pub struct Epoll {
    state: SpinLock<EpollState>,
}

impl Epoll {
    pub fn new() -> Self {
        Self {
            state: SpinLock::new(EpollState { entries: Vec::new() }),
        }
    }

    fn reaches(&self, target: &Epoll, depth: usize) -> Result<bool, Errno> {
        if core::ptr::eq(self, target) {
            return Ok(true);
        }
        let nested = self.state.lock().entries.clone();
        for entry in nested {
            if let Some(epoll) = entry.handle.as_epoll() {
                if depth >= EPOLL_MAX_DEPTH {
                    return Err(ELOOP);
                }
                if epoll.reaches(target, depth + 1)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    pub fn ctl(&self, operation: u64, fd: i32, handle: Arc<dyn Handle>, events: u32, data: u64) -> Result<(), Errno> {
        if events & EPOLL_EXCLUSIVE != 0 {
            return Err(EINVAL);
        }
        if let Some(nested) = handle.as_epoll() {
            if core::ptr::eq(self, nested) {
                return Err(EINVAL);
            }
            if nested.reaches(self, 0)? {
                return Err(ELOOP);
            }
        }
        let mut state = self.state.lock();
        let existing = state.entries.iter().position(|entry| {
            entry.fd == fd && Arc::ptr_eq(&entry.handle, &handle)
        });
        match operation {
            EPOLL_CTL_ADD => {
                if state.entries.iter().any(|entry| entry.fd == fd) {
                    return Err(EEXIST);
                }
                let last_generation = handle.poll_generation();
                state.entries.push(EpollEntry {
                    fd,
                    handle,
                    events: events & !(EPOLL_ET | EPOLL_ONESHOT),
                    data,
                    edge: events & EPOLL_ET != 0,
                    oneshot: events & EPOLL_ONESHOT != 0,
                    disabled: false,
                    last_ready: 0,
                    last_generation,
                });
            }
            EPOLL_CTL_MOD => {
                let index = existing.ok_or(ENOENT)?;
                let entry = &mut state.entries[index];
                entry.events = events & !(EPOLL_ET | EPOLL_ONESHOT);
                entry.data = data;
                entry.edge = events & EPOLL_ET != 0;
                entry.oneshot = events & EPOLL_ONESHOT != 0;
                entry.disabled = false;
                entry.last_ready = 0;
                entry.last_generation = handle.poll_generation();
            }
            EPOLL_CTL_DEL => {
                let index = existing.ok_or(ENOENT)?;
                state.entries.remove(index);
            }
            _ => return Err(EINVAL),
        }
        drop(state);
        notify();
        Ok(())
    }

    fn snapshot(&self) -> Vec<EpollEntry> {
        self.state.lock().entries.clone()
    }

    fn scan(&self, max_events: usize) -> Vec<EpollEvent> {
        let snapshot = self.snapshot();
        let mut scanned = Vec::with_capacity(snapshot.len());
        let mut ready_events = Vec::new();
        for entry in snapshot {
            if entry.disabled {
                continue;
            }
            let ready = entry.handle.poll_mask() & (entry.events | POLLERR | POLLHUP);
            let generation = entry.handle.poll_generation();
            let report = if entry.edge {
                let mut fresh = ready & !entry.last_ready;
                if generation != entry.last_generation {
                    fresh |= ready;
                }
                fresh
            } else {
                ready
            };
            let delivered = report != 0 && ready_events.len() < max_events;
            scanned.push((entry.clone(), ready, generation, report, delivered));
            if delivered {
                ready_events.push(EpollEvent {
                    events: report,
                    data: entry.data,
                });
            }
        }
        let mut state = self.state.lock();
        for (observed, ready, generation, report, delivered) in scanned {
            if let Some(current) = state.entries.iter_mut().find(|entry| {
                entry.fd == observed.fd && Arc::ptr_eq(&entry.handle, &observed.handle)
            }) {
                if report == 0 || delivered {
                    current.last_ready = ready;
                    current.last_generation = generation;
                }
                if delivered && current.oneshot {
                    current.disabled = true;
                }
            }
        }
        ready_events
    }

    fn wait(&self, max_events: usize, timeout: Option<u64>) -> Result<Vec<EpollEvent>, Errno> {
        let deadline = timeout.map(|ticks| pit::ticks().saturating_add(ticks));
        let _registration = Registration::new();
        loop {
            let generation = GENERATION.load(Ordering::Acquire);
            let events = self.scan(max_events);
            if !events.is_empty() {
                return Ok(events);
            }
            if scheduler::has_pending_signal() {
                return Err(EINTR);
            }
            let remaining = match deadline {
                None => FOREVER,
                Some(deadline) => {
                    let now = pit::ticks();
                    if now >= deadline {
                        return Ok(Vec::new());
                    }
                    deadline - now
                }
            };
            scheduler::sleep_unless(remaining, || GENERATION.load(Ordering::Acquire) != generation);
        }
    }

    fn ready(&self) -> bool {
        self.snapshot().iter().any(|entry| {
            !entry.disabled && entry.handle.poll_mask() & (entry.events | POLLERR | POLLHUP) != 0
        })
    }
}

impl Handle for Epoll {
    fn read(&self, _buffer: &mut [u8]) -> Result<usize, Errno> {
        Err(EBADF)
    }

    fn write(&self, _buffer: &[u8]) -> Result<usize, Errno> {
        Err(EBADF)
    }

    fn poll_mask(&self) -> u32 {
        if self.ready() { POLLIN } else { 0 }
    }

    fn stat(&self) -> Result<Stat, Errno> {
        Ok(Stat { kind: Kind::Char, size: 0, mtime: 0, ino: 0, dev: 0 })
    }

    fn as_epoll(&self) -> Option<&Epoll> {
        Some(self)
    }
}

pub fn sys_epoll_create1(flags: u64) -> Result<i64, Errno> {
    if flags & !EPOLL_CLOEXEC != 0 {
        return Err(EINVAL);
    }
    scheduler::fd_insert(Arc::new(Epoll::new())).map(|fd| fd as i64)
}

pub fn sys_epoll_create(size: u64) -> Result<i64, Errno> {
    if size as i32 <= 0 {
        return Err(EINVAL);
    }
    scheduler::fd_insert(Arc::new(Epoll::new())).map(|fd| fd as i64)
}

fn epoll_fd(fd: u64) -> Result<Arc<dyn Handle>, Errno> {
    let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
    if handle.as_epoll().is_none() {
        return Err(EINVAL);
    }
    Ok(handle)
}

pub fn sys_epoll_ctl(epfd: u64, operation: u64, fd: u64, event_pointer: u64) -> Result<i64, Errno> {
    if epfd == fd {
        return Err(EINVAL);
    }
    let epoll_handle = epoll_fd(epfd)?;
    let handle = scheduler::current_fd(fd as usize).ok_or(EBADF)?;
    let (events, data) = if operation == EPOLL_CTL_DEL {
        (0, 0)
    } else {
        let bytes = process::copy_from_user(event_pointer, 12).ok_or(EFAULT)?;
        (
            u32::from_le_bytes(bytes[..4].try_into().map_err(|_| EFAULT)?),
            u64::from_le_bytes(bytes[4..12].try_into().map_err(|_| EFAULT)?),
        )
    };
    epoll_handle.as_epoll().ok_or(EINVAL)?.ctl(operation, fd as i32, handle, events, data)?;
    Ok(0)
}

pub fn sys_epoll_wait(epfd: u64, events_pointer: u64, max_events: u64, timeout_ms: u64) -> Result<i64, Errno> {
    let max_events = max_events as i32;
    if max_events <= 0 {
        return Err(EINVAL);
    }
    let max_events = (max_events as usize).min(MAX_FDS);
    let timeout_ms = timeout_ms as i32;
    if timeout_ms < -1 {
        return Err(EINVAL);
    }
    let handle = epoll_fd(epfd)?;
    let timeout = if timeout_ms == -1 { None } else { ticks_from_ms(timeout_ms as i64) };
    let events = handle.as_epoll().ok_or(EINVAL)?.wait(max_events, timeout)?;
    let mut output = Vec::with_capacity(events.len() * 12);
    for event in &events {
        output.extend_from_slice(&event.events.to_le_bytes());
        output.extend_from_slice(&event.data.to_le_bytes());
    }
    if !output.is_empty() {
        process::copy_to_user(events_pointer, &output).ok_or(EFAULT)?;
    }
    Ok(events.len() as i64)
}

pub fn sys_epoll_pwait(
    epfd: u64,
    events: u64,
    max_events: u64,
    timeout_ms: u64,
    _sigmask: u64,
    _sigset_size: u64,
) -> Result<i64, Errno> {
    sys_epoll_wait(epfd, events, max_events, timeout_ms)
}
