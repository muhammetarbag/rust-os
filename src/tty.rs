use core::mem::size_of;

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use crate::print;
use crate::sync::SpinLock;
use crate::syscall::EINVAL;
use crate::vfs::Errno;
use crate::waitqueue::WaitQueue;

const NCCS: usize = 19;
const MAX_LINE: usize = 4096;

pub const VINTR: usize = 0;
pub const VQUIT: usize = 1;
pub const VERASE: usize = 2;
pub const VKILL: usize = 3;
pub const VEOF: usize = 4;
pub const VTIME: usize = 5;
pub const VMIN: usize = 6;
pub const VSTART: usize = 8;
pub const VSTOP: usize = 9;
pub const VSUSP: usize = 10;

pub const ISIG: u32 = 0x0001;
pub const ICANON: u32 = 0x0002;
pub const ECHO: u32 = 0x0008;
pub const ECHOE: u32 = 0x0010;
pub const ECHOK: u32 = 0x0020;
pub const ECHONL: u32 = 0x0040;
pub const NOFLSH: u32 = 0x0080;
pub const ICRNL: u32 = 0x0100;
pub const IXON: u32 = 0x0400;
pub const OPOST: u32 = 0x0001;
pub const ONLCR: u32 = 0x0004;
pub const CREAD: u32 = 0x0080;
pub const CS8: u32 = 0x0030;
pub const CLOCAL: u32 = 0x0800;

const IGNCR: u32 = 0x0080;
const INLCR: u32 = 0x0040;
const ECHOCTL: u32 = 0x0200;
const CTRL_C: u8 = 0x03;
const CTRL_Z: u8 = 0x1a;
const CTRL_D: u8 = 0x04;
const CTRL_Q: u8 = 0x11;
const CTRL_S: u8 = 0x13;
const DELETE: u8 = 0x7f;

const TCGETS: u64 = 0x5401;
const TCSETS: u64 = 0x5402;
const TCSETSW: u64 = 0x5403;
const TCSETSF: u64 = 0x5404;
const TIOCGPGRP: u64 = 0x540f;
const TIOCSPGRP: u64 = 0x5410;
const TIOCGWINSZ: u64 = 0x5413;
const TIOCSWINSZ: u64 = 0x5414;
const FIONREAD: u64 = 0x541b;

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Termios {
    pub c_iflag: u32,
    pub c_oflag: u32,
    pub c_cflag: u32,
    pub c_lflag: u32,
    pub c_line: u8,
    pub c_cc: [u8; NCCS],
}

const _: () = assert!(size_of::<Termios>() == 36);

impl Termios {
    const fn default_for_console() -> Self {
        let mut c_cc = [0; NCCS];
        c_cc[VINTR] = CTRL_C;
        c_cc[VQUIT] = 0x1c;
        c_cc[VERASE] = DELETE;
        c_cc[VKILL] = 0x15;
        c_cc[VEOF] = CTRL_D;
        c_cc[VTIME] = 0;
        c_cc[VMIN] = 1;
        c_cc[VSTART] = CTRL_Q;
        c_cc[VSTOP] = CTRL_S;
        c_cc[VSUSP] = CTRL_Z;
        Self {
            c_iflag: ICRNL | IXON,
            c_oflag: OPOST | ONLCR,
            c_cflag: CREAD | CS8 | CLOCAL,
            c_lflag: ISIG | ICANON | ECHO | ECHOE | ECHOK | ECHOCTL,
            c_line: 0,
            c_cc,
        }
    }

    fn decode(bytes: &[u8]) -> Result<Self, Errno> {
        if bytes.len() < size_of::<Self>() {
            return Err(EINVAL);
        }
        let mut c_cc = [0; NCCS];
        c_cc.copy_from_slice(&bytes[17..36]);
        Ok(Self {
            c_iflag: u32::from_ne_bytes(bytes[0..4].try_into().map_err(|_| EINVAL)?),
            c_oflag: u32::from_ne_bytes(bytes[4..8].try_into().map_err(|_| EINVAL)?),
            c_cflag: u32::from_ne_bytes(bytes[8..12].try_into().map_err(|_| EINVAL)?),
            c_lflag: u32::from_ne_bytes(bytes[12..16].try_into().map_err(|_| EINVAL)?),
            c_line: bytes[16],
            c_cc,
        })
    }

    fn encode(self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(size_of::<Self>());
        bytes.extend_from_slice(&self.c_iflag.to_ne_bytes());
        bytes.extend_from_slice(&self.c_oflag.to_ne_bytes());
        bytes.extend_from_slice(&self.c_cflag.to_ne_bytes());
        bytes.extend_from_slice(&self.c_lflag.to_ne_bytes());
        bytes.push(self.c_line);
        bytes.extend_from_slice(&self.c_cc);
        bytes
    }
}

struct State {
    termios: Termios,
    line: Vec<u8>,
    ready: VecDeque<u8>,
    eof: bool,
    foreground: u64,
    winsize: [u16; 4],
    input_sequence: u64,
}

#[derive(Clone, Debug, Default)]
pub struct InputEffect {
    pub echo: Vec<u8>,
    pub signal: Option<i32>,
    pub foreground: u64,
}

pub struct LineDiscipline {
    state: SpinLock<State>,
    readers: WaitQueue,
}

impl LineDiscipline {
    pub const fn new(rows: u16, columns: u16) -> Self {
        Self {
            state: SpinLock::new(State {
                termios: Termios::default_for_console(),
                line: Vec::new(),
                ready: VecDeque::new(),
                eof: false,
                foreground: 0,
                winsize: [rows, columns, 0, 0],
                input_sequence: 0,
            }),
            readers: WaitQueue::new(),
        }
    }

    pub fn input(&self, mut byte: u8) -> InputEffect {
        let mut effect = InputEffect::default();
        let mut wake = false;
        {
            let mut state = self.state.lock();
            state.input_sequence = state.input_sequence.wrapping_add(1);
            let termios = state.termios;

            if byte == b'\r' {
                if termios.c_iflag & IGNCR != 0 {
                    return effect;
                }
                if termios.c_iflag & ICRNL != 0 {
                    byte = b'\n';
                }
            } else if byte == b'\n' && termios.c_iflag & INLCR != 0 {
                byte = b'\r';
            }

            if termios.c_iflag & IXON != 0
                && (byte == termios.c_cc[VSTOP] || byte == termios.c_cc[VSTART])
            {
                return effect;
            }

            if termios.c_lflag & ISIG != 0 {
                let signal = if byte == termios.c_cc[VINTR] {
                    Some(crate::scheduler::SIGINT)
                } else if byte == termios.c_cc[VQUIT] {
                    Some(crate::scheduler::SIGQUIT)
                } else if byte == termios.c_cc[VSUSP] {
                    Some(crate::scheduler::SIGTSTP)
                } else {
                    None
                };
                if let Some(signal) = signal {
                    if termios.c_lflag & NOFLSH == 0 {
                        state.line.clear();
                        state.ready.clear();
                    }
                    if termios.c_lflag & ECHO != 0 {
                        effect.echo.extend_from_slice(match byte {
                            CTRL_C => b"^C\n",
                            CTRL_Z => b"^Z\n",
                            _ => b"^\\\n",
                        });
                    }
                    effect.signal = Some(signal);
                    effect.foreground = state.foreground;
                    wake = true;
                }
            }

            if effect.signal.is_none() {
                let canonical = termios.c_lflag & ICANON != 0;
                if canonical && byte == termios.c_cc[VERASE] {
                    if state.line.pop().is_some() && termios.c_lflag & ECHO != 0 {
                        if termios.c_lflag & ECHOE != 0 {
                            effect.echo.extend_from_slice(b"\x08 \x08");
                        } else {
                            effect.echo.push(byte);
                        }
                    }
                } else if canonical && byte == termios.c_cc[VKILL] {
                    let had_line = !state.line.is_empty();
                    state.line.clear();
                    if had_line && termios.c_lflag & ECHO != 0 {
                        if termios.c_lflag & ECHOK != 0 {
                            effect.echo.push(b'\n');
                        } else {
                            effect.echo.push(byte);
                        }
                    }
                } else if canonical && byte == termios.c_cc[VEOF] {
                    if state.line.is_empty() {
                        state.eof = true;
                    } else {
                        let line = core::mem::take(&mut state.line);
                        state.ready.extend(line);
                    }
                    wake = true;
                } else if canonical && byte == b'\n' {
                    if termios.c_lflag & (ECHO | ECHONL) != 0 {
                        effect.echo.push(b'\n');
                    }
                    state.line.push(byte);
                    let line = core::mem::take(&mut state.line);
                    state.ready.extend(line);
                    wake = true;
                } else if byte >= 0x20 || byte == b'\t' || !canonical {
                    if canonical {
                        if state.line.len() < MAX_LINE {
                            state.line.push(byte);
                            Self::echo_byte(&mut effect.echo, byte, termios);
                        }
                    } else {
                        state.ready.push_back(byte);
                        Self::echo_byte(&mut effect.echo, byte, termios);
                        wake = true;
                    }
                }
            }
        }
        if wake {
            self.readers.wake_all();
            crate::poll::notify();
        }
        effect
    }

    fn echo_byte(output: &mut Vec<u8>, byte: u8, termios: Termios) {
        if termios.c_lflag & ECHO == 0 {
            return;
        }
        if byte < 0x20 && byte != b'\t' && termios.c_lflag & ECHOCTL != 0 {
            output.extend_from_slice(&[b'^', byte + b'@']);
        } else if byte == 0x7f && termios.c_lflag & ECHOCTL != 0 {
            output.extend_from_slice(b"^?");
        } else {
            output.push(byte);
        }
    }

    pub fn read(&self, buffer: &mut [u8], nonblocking: bool) -> Result<usize, Errno> {
        if buffer.is_empty() {
            return Ok(0);
        }
        let mut elapsed = 0u64;
        let mut observed_sequence = 0u64;
        let mut interbyte_elapsed = 0u64;
        loop {
            let (termios, available, sequence) = {
                let state = self.state.lock();
                (state.termios, state.ready.len(), state.input_sequence)
            };
            if termios.c_lflag & ICANON != 0 {
                let mut state = self.state.lock();
                if !state.ready.is_empty() {
                    let mut count = 0;
                    while count < buffer.len() {
                        let Some(byte) = state.ready.pop_front() else {
                            break;
                        };
                        buffer[count] = byte;
                        count += 1;
                        if byte == b'\n' {
                            break;
                        }
                    }
                    return Ok(count);
                }
                if state.eof {
                    state.eof = false;
                    return Ok(0);
                }
            } else {
                let minimum = usize::from(termios.c_cc[VMIN]).min(buffer.len());
                let timeout = u64::from(termios.c_cc[VTIME]) * 10;
                let ready = if minimum == 0 {
                    available > 0
                } else {
                    available >= minimum
                };
                if ready {
                    return Ok(self.drain(buffer));
                }
                if minimum == 0 && timeout == 0 {
                    return Ok(self.drain(buffer));
                }
                if minimum == 0 && elapsed >= timeout {
                    return Ok(self.drain(buffer));
                }
                if minimum > 0 && timeout != 0 && available > 0 {
                    if sequence != observed_sequence {
                        observed_sequence = sequence;
                        interbyte_elapsed = 0;
                    } else if interbyte_elapsed >= timeout {
                        return Ok(self.drain(buffer));
                    }
                }
            }
            if nonblocking {
                return Err(crate::syscall::EAGAIN);
            }
            if crate::scheduler::has_pending_signal() {
                return Err(crate::syscall::EINTR);
            }
            if termios.c_lflag & ICANON != 0
                || (termios.c_cc[VMIN] > 0 && termios.c_cc[VTIME] == 0)
                || (termios.c_cc[VMIN] > 0 && available == 0)
            {
                if !self.readers.wait_until(|| {
                    let state = self.state.lock();
                    if state.termios.c_lflag & ICANON != 0 {
                        !state.ready.is_empty() || state.eof
                    } else {
                        state.ready.len() >= usize::from(state.termios.c_cc[VMIN]).min(buffer.len())
                            || state.eof
                    }
                }) {
                    return Err(crate::syscall::EINTR);
                }
            } else {
                crate::scheduler::sleep(1);
                elapsed += 1;
                interbyte_elapsed += 1;
            }
        }
    }

    fn drain(&self, buffer: &mut [u8]) -> usize {
        let mut state = self.state.lock();
        let count = buffer.len().min(state.ready.len());
        for byte in buffer.iter_mut().take(count) {
            *byte = state.ready.pop_front().unwrap_or_default();
        }
        count
    }

    pub fn poll_mask(&self) -> u32 {
        let state = self.state.lock();
        let readable = !state.ready.is_empty() || state.eof;
        crate::poll::POLLOUT | if readable { crate::poll::POLLIN } else { 0 }
    }

    pub fn termios(&self) -> Termios {
        self.state.lock().termios
    }

    pub fn set_termios(&self, termios: Termios, flush: bool) {
        let mut state = self.state.lock();
        if flush {
            state.line.clear();
            state.ready.clear();
            state.eof = false;
        } else if state.termios.c_lflag & ICANON != 0 && termios.c_lflag & ICANON == 0 {
            let line = core::mem::take(&mut state.line);
            state.ready.extend(line);
        }
        state.termios = termios;
        drop(state);
        self.readers.wake_all();
        crate::poll::notify();
    }

    pub fn foreground(&self) -> u64 {
        self.state.lock().foreground
    }

    pub fn set_foreground(&self, pgid: u64) {
        self.state.lock().foreground = pgid;
    }

    pub fn winsize(&self) -> [u16; 4] {
        self.state.lock().winsize
    }

    pub fn set_winsize(&self, winsize: [u16; 4]) -> Option<u64> {
        let mut state = self.state.lock();
        if state.winsize == winsize {
            return None;
        }
        state.winsize = winsize;
        Some(state.foreground)
    }

    pub fn input_available(&self) -> usize {
        self.state.lock().ready.len()
    }

    pub fn process_output(&self, bytes: &[u8]) -> Vec<u8> {
        let termios = self.termios();
        let mut output = Vec::with_capacity(bytes.len());
        for &byte in bytes {
            if byte == b'\n' && termios.c_oflag & (OPOST | ONLCR) == (OPOST | ONLCR) {
                output.push(b'\r');
            }
            output.push(byte);
        }
        output
    }

    pub fn ioctl(&self, request: u64, input: Option<&[u8]>) -> Result<Option<Vec<u8>>, Errno> {
        match request {
            TCGETS => Ok(Some(self.termios().encode())),
            TCSETS | TCSETSW | TCSETSF => {
                let termios = Termios::decode(input.ok_or(EINVAL)?)?;
                self.set_termios(termios, request == TCSETSF);
                Ok(None)
            }
            TIOCGWINSZ => {
                let mut out = Vec::with_capacity(8);
                for value in self.winsize() {
                    out.extend_from_slice(&value.to_ne_bytes());
                }
                Ok(Some(out))
            }
            TIOCSWINSZ => {
                let bytes = input.ok_or(EINVAL)?;
                if bytes.len() < 8 {
                    return Err(EINVAL);
                }
                let mut winsize = [0; 4];
                for (index, value) in winsize.iter_mut().enumerate() {
                    let offset = index * 2;
                    *value = u16::from_ne_bytes(
                        bytes[offset..offset + 2].try_into().map_err(|_| EINVAL)?,
                    );
                }
                if let Some(pgid) = self.set_winsize(winsize)
                    && pgid != 0
                {
                    crate::scheduler::send_signal_group(pgid, crate::scheduler::SIGWINCH);
                }
                Ok(None)
            }
            TIOCGPGRP => Ok(Some((self.foreground() as i32).to_ne_bytes().to_vec())),
            TIOCSPGRP => {
                let bytes = input.ok_or(EINVAL)?;
                if bytes.len() < 4 {
                    return Err(EINVAL);
                }
                let pgid = i32::from_ne_bytes(bytes[..4].try_into().map_err(|_| EINVAL)?);
                if pgid < 0 {
                    return Err(EINVAL);
                }
                self.set_foreground(pgid as u64);
                Ok(None)
            }
            FIONREAD => Ok(Some((self.input_available() as i32).to_ne_bytes().to_vec())),
            _ => Err(crate::syscall::ENOTTY),
        }
    }
}

static CONSOLE_TTY: LineDiscipline = LineDiscipline::new(25, 80);

/// Processes console input through its termios discipline.
pub fn input(byte: u8) {
    let effect = CONSOLE_TTY.input(byte);
    if !effect.echo.is_empty() {
        write_console(&effect.echo);
    }
    if let Some(signal) = effect.signal {
        if effect.foreground != 0 {
            crate::scheduler::send_signal_group(effect.foreground, signal);
        } else if signal == crate::scheduler::SIGINT {
            let _ = CONSOLE_TTY.input(b'\n');
        }
    }
}

pub fn read(buffer: &mut [u8], nonblocking: bool) -> Result<usize, Errno> {
    CONSOLE_TTY.read(buffer, nonblocking)
}

pub fn poll_mask() -> u32 {
    CONSOLE_TTY.poll_mask()
}

pub fn console_ioctl(request: u64, input: Option<&[u8]>) -> Result<Option<Vec<u8>>, Errno> {
    CONSOLE_TTY.ioctl(request, input)
}

pub fn set_foreground(pgid: u64) {
    CONSOLE_TTY.set_foreground(pgid);
}

pub fn set_console_dimensions(rows: u16, columns: u16) {
    let _ = CONSOLE_TTY.set_winsize([rows, columns, 0, 0]);
}

pub fn write_console(bytes: &[u8]) {
    let output = CONSOLE_TTY.process_output(bytes);
    print!("{}", alloc::string::String::from_utf8_lossy(&output));
}
