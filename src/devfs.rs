use core::sync::atomic::{AtomicU64, Ordering};

use alloc::collections::VecDeque;
use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::files::{Console, Handle, O_NONBLOCK};
use crate::sync::SpinLock;
use crate::syscall::{EAGAIN, EIO, EISDIR, ENOENT, ENOTDIR};
use crate::tty::LineDiscipline;
use crate::vfs::{Errno, Filesystem, InodeId, Kind, Stat};
use crate::waitqueue::WaitQueue;

const ROOT: InodeId = 0;
const NULL: InodeId = 1;
const ZERO: InodeId = 2;
const PTS_DIR: InodeId = 3;
const PTMX: InodeId = 4;
const TTY: InodeId = 5;
const PTS_BASE: InodeId = 0x1000;
const TIOCGPTN: u64 = 0x8004_5430;
const TIOCSPTLCK: u64 = 0x4004_5431;
const DEVICES: [(&str, InodeId); 5] = [
    ("null", NULL),
    ("zero", ZERO),
    ("pts", PTS_DIR),
    ("ptmx", PTMX),
    ("tty", TTY),
];

static NEXT_PTY_ID: AtomicU64 = AtomicU64::new(0);
static PTYS: SpinLock<Vec<Arc<PtyPair>>> = SpinLock::new(Vec::new());

struct PtyState {
    master_input: VecDeque<u8>,
    master_open: bool,
    slave_opens: usize,
    slave_locked: bool,
}

struct PtyPair {
    id: u64,
    discipline: LineDiscipline,
    state: SpinLock<PtyState>,
    master_readers: WaitQueue,
}

impl PtyPair {
    fn new() -> Arc<Self> {
        let id = NEXT_PTY_ID.fetch_add(1, Ordering::Relaxed);
        let (rows, columns) = crate::fbcon::dimensions();
        let pty = Arc::new(Self {
            id,
            discipline: LineDiscipline::new(rows, columns),
            state: SpinLock::new(PtyState {
                master_input: VecDeque::new(),
                master_open: true,
                slave_opens: 0,
                slave_locked: true,
            }),
            master_readers: WaitQueue::new(),
        });
        PTYS.lock().push(pty.clone());
        pty
    }

    fn get(id: u64) -> Result<Arc<Self>, Errno> {
        PTYS.lock()
            .iter()
            .find(|pty| pty.id == id)
            .cloned()
            .ok_or(ENOENT)
    }

    fn remove_if_unused(&self) {
        let unused = {
            let state = self.state.lock();
            !state.master_open && state.slave_opens == 0
        };
        if unused {
            PTYS.lock().retain(|pty| pty.id != self.id);
        }
    }

    fn push_master_input(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.state.lock().master_input.extend(bytes.iter().copied());
        self.master_readers.wake_all();
        crate::poll::notify();
    }

    fn master_read(&self, buffer: &mut [u8], nonblocking: bool) -> Result<usize, Errno> {
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            {
                let mut state = self.state.lock();
                if !state.master_input.is_empty() {
                    let count = buffer.len().min(state.master_input.len());
                    for byte in buffer.iter_mut().take(count) {
                        if let Some(value) = state.master_input.pop_front() {
                            *byte = value;
                        }
                    }
                    return Ok(count);
                }
                if state.slave_opens == 0 {
                    return Err(EIO);
                }
            }
            if nonblocking {
                return Err(EAGAIN);
            }
            if !self.master_readers.wait_until(|| {
                let state = self.state.lock();
                !state.master_input.is_empty() || state.slave_opens == 0
            }) {
                return Err(crate::syscall::EINTR);
            }
        }
    }

    fn slave_write(&self, bytes: &[u8]) -> Result<usize, Errno> {
        if !self.state.lock().master_open {
            return Err(EIO);
        }
        let output = self.discipline.process_output(bytes);
        self.push_master_input(&output);
        Ok(bytes.len())
    }

    fn master_write(&self, bytes: &[u8]) -> Result<usize, Errno> {
        if self.state.lock().slave_opens == 0 {
            return Err(EIO);
        }
        for &byte in bytes {
            let effect = self.discipline.input(byte);
            self.push_master_input(&effect.echo);
            if let Some(signal) = effect.signal
                && effect.foreground != 0
            {
                crate::scheduler::send_signal_group(effect.foreground, signal);
            }
        }
        Ok(bytes.len())
    }
}

struct PtyMaster {
    pty: Arc<PtyPair>,
    flags: AtomicU64,
}

impl Drop for PtyMaster {
    fn drop(&mut self) {
        self.pty.state.lock().master_open = false;
        self.pty.master_readers.wake_all();
        crate::poll::notify();
        self.pty.remove_if_unused();
    }
}

impl Handle for PtyMaster {
    fn read(&self, buffer: &mut [u8]) -> Result<usize, Errno> {
        self.pty
            .master_read(buffer, self.status_flags() & O_NONBLOCK != 0)
    }

    fn write(&self, buffer: &[u8]) -> Result<usize, Errno> {
        self.pty.master_write(buffer)
    }

    fn is_tty(&self) -> bool {
        true
    }

    fn ioctl(&self, request: u64, input: Option<&[u8]>) -> Result<Option<Vec<u8>>, Errno> {
        match request {
            TIOCGPTN => Ok(Some((self.pty.id as u32).to_ne_bytes().to_vec())),
            TIOCSPTLCK => {
                let bytes = input.ok_or(crate::syscall::EINVAL)?;
                let locked = i32::from_ne_bytes(
                    bytes
                        .get(..4)
                        .ok_or(crate::syscall::EINVAL)?
                        .try_into()
                        .map_err(|_| crate::syscall::EINVAL)?,
                );
                self.pty.state.lock().slave_locked = locked != 0;
                Ok(None)
            }
            _ => self.pty.discipline.ioctl(request, input),
        }
    }

    fn status_flags(&self) -> u64 {
        self.flags.load(Ordering::Relaxed)
    }

    fn set_status_flags(&self, flags: u64) -> Result<(), Errno> {
        self.flags.store(flags, Ordering::Relaxed);
        Ok(())
    }

    fn poll_mask(&self) -> u32 {
        let state = self.pty.state.lock();
        let mut mask = crate::poll::POLLOUT;
        if !state.master_input.is_empty() {
            mask |= crate::poll::POLLIN;
        }
        if state.slave_opens == 0 {
            mask |= crate::poll::POLLHUP;
        }
        mask
    }
}

struct PtySlave {
    pty: Arc<PtyPair>,
    flags: AtomicU64,
}

impl Drop for PtySlave {
    fn drop(&mut self) {
        let mut state = self.pty.state.lock();
        state.slave_opens = state.slave_opens.saturating_sub(1);
        drop(state);
        self.pty.master_readers.wake_all();
        crate::poll::notify();
        self.pty.remove_if_unused();
    }
}

impl Handle for PtySlave {
    fn read(&self, buffer: &mut [u8]) -> Result<usize, Errno> {
        if !self.pty.state.lock().master_open {
            return Err(EIO);
        }
        self.pty
            .discipline
            .read(buffer, self.status_flags() & O_NONBLOCK != 0)
    }

    fn write(&self, buffer: &[u8]) -> Result<usize, Errno> {
        self.pty.slave_write(buffer)
    }

    fn is_tty(&self) -> bool {
        true
    }

    fn ioctl(&self, request: u64, input: Option<&[u8]>) -> Result<Option<Vec<u8>>, Errno> {
        self.pty.discipline.ioctl(request, input)
    }

    fn status_flags(&self) -> u64 {
        self.flags.load(Ordering::Relaxed)
    }

    fn set_status_flags(&self, flags: u64) -> Result<(), Errno> {
        self.flags.store(flags, Ordering::Relaxed);
        Ok(())
    }

    fn poll_mask(&self) -> u32 {
        let mut mask = self.pty.discipline.poll_mask();
        if !self.pty.state.lock().master_open {
            mask |= crate::poll::POLLHUP;
        }
        mask
    }
}

/// `/dev`: null/zero, controlling terminal and Unix-style PTY master/slave nodes.
pub struct DevFs;

impl Filesystem for DevFs {
    fn fs_type(&self) -> &'static str {
        "devtmpfs"
    }

    fn root(&self) -> InodeId {
        ROOT
    }

    fn lookup(&self, dir: InodeId, name: &str) -> Result<InodeId, Errno> {
        if dir == PTS_DIR {
            let id = name.parse::<u64>().map_err(|_| ENOENT)?;
            PtyPair::get(id)?;
            return Ok(PTS_BASE + id);
        }
        if dir != ROOT {
            return Err(ENOTDIR);
        }
        DEVICES
            .iter()
            .find(|(device, _)| *device == name)
            .map(|&(_, inode)| inode)
            .ok_or(ENOENT)
    }

    fn stat(&self, inode: InodeId) -> Result<Stat, Errno> {
        let kind = match inode {
            ROOT | PTS_DIR => Kind::Dir,
            NULL | ZERO | PTMX | TTY => Kind::Char,
            value if value >= PTS_BASE => {
                PtyPair::get(value - PTS_BASE)?;
                Kind::Char
            }
            _ => return Err(ENOENT),
        };
        Ok(Stat {
            kind,
            size: if inode == ROOT {
                DEVICES.len() as u64
            } else {
                0
            },
            mtime: 0,
            ino: inode,
            dev: 0,
        })
    }

    fn read(&self, inode: InodeId, _offset: u64, buffer: &mut [u8]) -> Result<usize, Errno> {
        match inode {
            NULL => Ok(0),
            ZERO => {
                buffer.fill(0);
                Ok(buffer.len())
            }
            ROOT | PTS_DIR => Err(EISDIR),
            _ => Err(ENOENT),
        }
    }

    fn write(&self, inode: InodeId, _offset: u64, buffer: &[u8]) -> Result<usize, Errno> {
        match inode {
            NULL | ZERO => Ok(buffer.len()),
            ROOT | PTS_DIR => Err(EISDIR),
            _ => Err(ENOENT),
        }
    }

    fn readdir(&self, dir: InodeId, index: usize) -> Result<Option<String>, Errno> {
        if dir == ROOT {
            return Ok(DEVICES.get(index).map(|(name, _)| name.to_string()));
        }
        if dir == PTS_DIR {
            return Ok(PTYS.lock().get(index).map(|pty| pty.id.to_string()));
        }
        Err(ENOTDIR)
    }

    fn open_handle(&self, inode: InodeId, flags: u64) -> Result<Option<Arc<dyn Handle>>, Errno> {
        match inode {
            PTMX => {
                let pty = PtyPair::new();
                Ok(Some(Arc::new(PtyMaster {
                    pty,
                    flags: AtomicU64::new(flags),
                })))
            }
            TTY => Ok(Some(Arc::new(Console::new()))),
            value if value >= PTS_BASE => {
                let pty = PtyPair::get(value - PTS_BASE)?;
                let mut state = pty.state.lock();
                if state.slave_locked {
                    return Err(EIO);
                }
                state.slave_opens += 1;
                drop(state);
                Ok(Some(Arc::new(PtySlave {
                    pty,
                    flags: AtomicU64::new(flags),
                })))
            }
            _ => Ok(None),
        }
    }
}
