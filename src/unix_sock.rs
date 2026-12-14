use core::sync::atomic::{AtomicU64, Ordering};

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;

use crate::files::{Handle, O_NONBLOCK};
use crate::poll::{POLLERR, POLLHUP, POLLIN, POLLOUT};
use crate::sync::SpinLock;
use crate::syscall::{
    EADDRINUSE, EAGAIN, ECONNREFUSED, EINTR, EINVAL, EISCONN, EMSGSIZE, ENOTCONN, ENOTSOCK, EPIPE,
};
use crate::vfs::{Errno, Kind, Stat};
use crate::waitqueue::WaitQueue;

const STREAM_CAPACITY: usize = 64 * 1024;
const MAX_DATAGRAM: usize = 65_507;

struct StreamState {
    buffers: [VecDeque<u8>; 2],
    write_closed: [bool; 2],
    read_closed: [bool; 2],
    closed: [bool; 2],
}

struct StreamConnection {
    state: SpinLock<StreamState>,
    waiters: WaitQueue,
}

impl StreamConnection {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: SpinLock::new(StreamState {
                buffers: [VecDeque::new(), VecDeque::new()],
                write_closed: [false; 2],
                read_closed: [false; 2],
                closed: [false; 2],
            }),
            waiters: WaitQueue::new(),
        })
    }
}

struct Datagram {
    sender: Option<String>,
    data: Vec<u8>,
}

enum SocketState {
    Unbound,
    Bound,
    Listening {
        backlog: usize,
        pending: VecDeque<(Arc<StreamConnection>, usize)>,
    },
    Connected {
        connection: Arc<StreamConnection>,
        side: usize,
    },
    Datagram {
        path: Option<String>,
        queue: VecDeque<Datagram>,
    },
}

pub struct UnixSocket {
    stream: bool,
    state: SpinLock<SocketState>,
    waiters: WaitQueue,
    flags: AtomicU64,
    self_ref: Weak<UnixSocket>,
}

static BOUND: SpinLock<Vec<(String, Weak<UnixSocket>)>> = SpinLock::new(Vec::new());

impl UnixSocket {
    pub fn new(stream: bool) -> Arc<Self> {
        Arc::new_cyclic(|self_ref| Self {
            stream,
            state: SpinLock::new(if stream {
                SocketState::Unbound
            } else {
                SocketState::Datagram {
                    path: None,
                    queue: VecDeque::new(),
                }
            }),
            waiters: WaitQueue::new(),
            flags: AtomicU64::new(2),
            self_ref: self_ref.clone(),
        })
    }

    pub fn pair() -> (Arc<dyn Handle>, Arc<dyn Handle>) {
        let connection = StreamConnection::new();
        let left = Self::new(true);
        let right = Self::new(true);
        *left.state.lock() = SocketState::Connected {
            connection: connection.clone(),
            side: 0,
        };
        *right.state.lock() = SocketState::Connected {
            connection,
            side: 1,
        };
        (left, right)
    }

    fn connection(&self) -> Result<(Arc<StreamConnection>, usize), Errno> {
        match &*self.state.lock() {
            SocketState::Connected { connection, side } => Ok((connection.clone(), *side)),
            _ => Err(ENOTCONN),
        }
    }

    fn find_bound(path: &str) -> Option<Arc<Self>> {
        let mut bound = BOUND.lock();
        let mut result = None;
        bound.retain(|(name, socket)| {
            let Some(socket) = socket.upgrade() else {
                return false;
            };
            if name == path {
                result = Some(socket);
            }
            true
        });
        result
    }

    fn register(&self, path: &str) -> Result<(), Errno> {
        let valid_state = matches!(&*self.state.lock(), SocketState::Unbound)
            || matches!(
                &*self.state.lock(),
                SocketState::Datagram { path: None, .. }
            );
        if !valid_state {
            return Err(EINVAL);
        }
        {
            let mut bound = BOUND.lock();
            bound.retain(|(_, socket)| socket.strong_count() > 0);
            if bound.iter().any(|(name, _)| name == path) {
                return Err(EADDRINUSE);
            }
            bound.push((path.into(), self.self_ref.clone()));
        }
        let mut state = self.state.lock();
        match &mut *state {
            SocketState::Unbound => *state = SocketState::Bound,
            SocketState::Datagram {
                path: bound_path, ..
            } if bound_path.is_none() => {
                *bound_path = Some(path.into());
            }
            _ => return Err(EINVAL),
        }
        Ok(())
    }

    fn read_stream(&self, buffer: &mut [u8]) -> Result<usize, Errno> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let (connection, side) = self.connection()?;
        let nonblocking = self.status_flags() & O_NONBLOCK != 0;
        let mut count = 0;
        let mut would_block = false;
        let satisfied = connection.waiters.wait_until(|| {
            let mut state = connection.state.lock();
            let incoming = 1 - side;
            if !state.buffers[incoming].is_empty() {
                while count < buffer.len() {
                    match state.buffers[incoming].pop_front() {
                        Some(byte) => {
                            buffer[count] = byte;
                            count += 1;
                        }
                        None => break,
                    }
                }
                true
            } else {
                if state.write_closed[incoming] || state.closed[incoming] {
                    true
                } else {
                    would_block = nonblocking;
                    nonblocking
                }
            }
        });
        if !satisfied {
            return Err(EINTR);
        }
        if would_block {
            return Err(EAGAIN);
        }
        if count > 0 {
            connection.waiters.wake_all();
            crate::poll::notify();
        }
        Ok(count)
    }

    fn write_stream(&self, buffer: &[u8]) -> Result<usize, Errno> {
        let (connection, side) = self.connection()?;
        let peer = 1 - side;
        let mut written = 0;
        let mut broken = false;
        let nonblocking = self.status_flags() & O_NONBLOCK != 0;
        while written < buffer.len() && !broken {
            let mut would_block = false;
            let satisfied = connection.waiters.wait_until(|| {
                let mut state = connection.state.lock();
                if state.closed[peer] || state.read_closed[peer] {
                    broken = true;
                    return true;
                }
                let room = STREAM_CAPACITY - state.buffers[side].len();
                if room == 0 {
                    if nonblocking {
                        would_block = true;
                        return true;
                    }
                    return false;
                }
                let count = room.min(buffer.len() - written);
                state.buffers[side].extend(buffer[written..written + count].iter().copied());
                written += count;
                true
            });
            connection.waiters.wake_all();
            crate::poll::notify();
            if !satisfied {
                break;
            }
            if would_block {
                if written == 0 {
                    return Err(EAGAIN);
                }
                break;
            }
        }
        if broken {
            crate::scheduler::raise_signal_self(crate::scheduler::SIGPIPE);
            if written == 0 {
                return Err(EPIPE);
            }
        }
        Ok(written)
    }

    fn read_datagram(&self, buffer: &mut [u8]) -> Result<(usize, Option<String>), Errno> {
        let mut output = None;
        let mut count = 0;
        let mut would_block = false;
        let nonblocking = self.status_flags() & O_NONBLOCK != 0;
        let satisfied = self.waiters.wait_until(|| {
            let mut state = self.state.lock();
            let SocketState::Datagram { queue, .. } = &mut *state else {
                return true;
            };
            if let Some(message) = queue.pop_front() {
                count = buffer.len().min(message.data.len());
                buffer[..count].copy_from_slice(&message.data[..count]);
                output = message.sender;
                true
            } else {
                would_block = nonblocking;
                nonblocking
            }
        });
        if !satisfied {
            return Err(EINTR);
        }
        if would_block {
            return Err(EAGAIN);
        }
        crate::poll::notify();
        Ok((count, output))
    }

    fn send_datagram(&self, path: &str, data: &[u8]) -> Result<usize, Errno> {
        if data.len() > MAX_DATAGRAM {
            return Err(EMSGSIZE);
        }
        let target = Self::find_bound(path).ok_or(ECONNREFUSED)?;
        let sender = match &*self.state.lock() {
            SocketState::Datagram { path, .. } => path.clone(),
            _ => return Err(ENOTSOCK),
        };
        {
            let mut state = target.state.lock();
            let SocketState::Datagram { queue, .. } = &mut *state else {
                return Err(ECONNREFUSED);
            };
            queue.push_back(Datagram {
                sender,
                data: data.to_vec(),
            });
        }
        target.waiters.wake_all();
        crate::poll::notify();
        Ok(data.len())
    }
}

impl Handle for UnixSocket {
    fn read(&self, buffer: &mut [u8]) -> Result<usize, Errno> {
        if self.stream {
            self.read_stream(buffer)
        } else {
            self.read_datagram(buffer).map(|(count, _)| count)
        }
    }

    fn write(&self, buffer: &[u8]) -> Result<usize, Errno> {
        if self.stream {
            self.write_stream(buffer)
        } else {
            Err(ENOTCONN)
        }
    }

    fn poll_mask(&self) -> u32 {
        if self.stream {
            let (connection, side) = match &*self.state.lock() {
                SocketState::Listening { pending, .. } => {
                    return if pending.is_empty() { 0 } else { POLLIN };
                }
                SocketState::Connected { connection, side } => (connection.clone(), *side),
                _ => return 0,
            };
            let state = connection.state.lock();
            let peer = 1 - side;
            let mut mask = 0;
            if !state.buffers[peer].is_empty() || state.write_closed[peer] || state.closed[peer] {
                mask |= POLLIN;
            }
            if !state.closed[peer]
                && !state.read_closed[peer]
                && state.buffers[side].len() < STREAM_CAPACITY
            {
                mask |= POLLOUT;
            }
            if state.closed[peer] || state.write_closed[peer] {
                mask |= POLLHUP;
            }
            if state.closed[peer] || state.read_closed[peer] {
                mask |= POLLERR;
            }
            mask
        } else {
            let state = self.state.lock();
            let SocketState::Datagram { queue, .. } = &*state else {
                return 0;
            };
            POLLOUT | if queue.is_empty() { 0 } else { POLLIN }
        }
    }

    fn bind(&self, _port: u16) -> Result<(), Errno> {
        Err(ENOTSOCK)
    }

    fn unix_bind(&self, path: &str) -> Result<(), Errno> {
        self.register(path)
    }

    fn unix_connect(&self, path: &str) -> Result<(), Errno> {
        let listener = Self::find_bound(path).ok_or(crate::syscall::ENOENT)?;
        if !self.stream {
            return Err(ENOTSOCK);
        }
        if !matches!(&*self.state.lock(), SocketState::Unbound) {
            return Err(EISCONN);
        }
        let connection = StreamConnection::new();
        {
            let mut listener_state = listener.state.lock();
            let SocketState::Listening {
                backlog, pending, ..
            } = &mut *listener_state
            else {
                return Err(ECONNREFUSED);
            };
            if pending.len() >= *backlog {
                return Err(EAGAIN);
            }
            pending.push_back((connection.clone(), 1));
        }
        {
            let mut state = self.state.lock();
            *state = SocketState::Connected {
                connection,
                side: 0,
            };
        }
        listener.waiters.wake_all();
        crate::poll::notify();
        Ok(())
    }

    fn unix_listen(&self, backlog: usize) -> Result<(), Errno> {
        if !self.stream {
            return Err(ENOTSOCK);
        }
        let mut state = self.state.lock();
        let SocketState::Bound = &*state else {
            return Err(EINVAL);
        };
        *state = SocketState::Listening {
            backlog: backlog.max(1),
            pending: VecDeque::new(),
        };
        Ok(())
    }

    fn unix_accept(&self) -> Result<Arc<dyn Handle>, Errno> {
        let mut accepted = None;
        let mut would_block = false;
        let nonblocking = self.status_flags() & O_NONBLOCK != 0;
        let satisfied = self.waiters.wait_until(|| {
            let mut state = self.state.lock();
            let SocketState::Listening { pending, .. } = &mut *state else {
                return true;
            };
            accepted = pending.pop_front();
            if accepted.is_some() {
                return true;
            }
            would_block = nonblocking;
            nonblocking
        });
        if !satisfied {
            return Err(EINTR);
        }
        if would_block {
            return Err(EAGAIN);
        }
        let (connection, side) = accepted.ok_or(ENOTSOCK)?;
        let socket = Self::new(true);
        *socket.state.lock() = SocketState::Connected { connection, side };
        Ok(socket)
    }

    fn unix_send_to(&self, path: &str, data: &[u8]) -> Result<usize, Errno> {
        self.send_datagram(path, data)
    }

    fn unix_recv_from(&self, buffer: &mut [u8]) -> Result<(usize, Option<String>), Errno> {
        if self.stream {
            self.read_stream(buffer).map(|count| (count, None))
        } else {
            self.read_datagram(buffer)
        }
    }

    fn is_unix_socket(&self) -> bool {
        true
    }

    fn shutdown(&self, how: u32) -> Result<(), Errno> {
        if !self.stream || how > 2 {
            return Err(EINVAL);
        }
        let (connection, side) = self.connection()?;
        {
            let mut state = connection.state.lock();
            if how == 0 || how == 2 {
                state.read_closed[side] = true;
            }
            if how == 1 || how == 2 {
                state.write_closed[side] = true;
            }
        }
        connection.waiters.wake_all();
        crate::poll::notify();
        Ok(())
    }

    fn status_flags(&self) -> u64 {
        self.flags.load(Ordering::Relaxed)
    }

    fn set_status_flags(&self, flags: u64) -> Result<(), Errno> {
        self.flags.store(flags, Ordering::Relaxed);
        Ok(())
    }

    fn stat(&self) -> Result<Stat, Errno> {
        Ok(Stat {
            kind: Kind::Char,
            size: 0,
            mtime: 0,
            ino: 0,
            dev: 0,
        })
    }
}

impl Drop for UnixSocket {
    fn drop(&mut self) {
        if let SocketState::Connected { connection, side } = &*self.state.lock() {
            let mut state = connection.state.lock();
            state.closed[*side] = true;
            state.write_closed[*side] = true;
            drop(state);
            connection.waiters.wake_all();
            crate::poll::notify();
        }
    }
}
