use alloc::vec::Vec;

use crate::cpu;
use crate::scheduler;
use crate::sync::SpinLock;
use crate::syscall;

const FUTEX_WAIT: u64 = 0;
const FUTEX_WAKE: u64 = 1;
const FUTEX_REQUEUE: u64 = 3;
const FUTEX_PRIVATE_FLAG: u64 = 128;
const FUTEX_CLOCK_REALTIME: u64 = 256;
const NANOS_PER_SECOND: u128 = 1_000_000_000;

#[derive(Clone, Copy)]
struct Waiter {
    root: u64,
    address: u64,
    tid: u64,
}

static WAITERS: SpinLock<Vec<Waiter>> = SpinLock::new(Vec::new());

fn key(address: u64) -> Option<(u64, u64)> {
    let aspace = scheduler::current_aspace()?;
    Some((aspace.identity(), address))
}

fn read_word(address: u64) -> Result<u32, i64> {
    let bytes = crate::process::copy_from_user(address, 4).ok_or(syscall::EFAULT)?;
    Ok(u32::from_le_bytes(
        bytes.try_into().map_err(|_| syscall::EFAULT)?,
    ))
}

fn timeout_ticks(address: u64) -> Result<Option<u64>, i64> {
    if address == 0 {
        return Ok(None);
    }
    let bytes = crate::process::copy_from_user(address, 16).ok_or(syscall::EFAULT)?;
    let seconds = i64::from_le_bytes(bytes[..8].try_into().map_err(|_| syscall::EFAULT)?);
    let nanoseconds = i64::from_le_bytes(bytes[8..].try_into().map_err(|_| syscall::EFAULT)?);
    if seconds < 0 || !(0..1_000_000_000).contains(&nanoseconds) {
        return Err(syscall::EINVAL);
    }
    let duration = (seconds as u128)
        .saturating_mul(NANOS_PER_SECOND)
        .saturating_add(nanoseconds as u128);
    if duration == 0 {
        return Ok(Some(0));
    }
    let hz = crate::pit::ticks_per_second().max(1) as u128;
    let ticks = duration
        .saturating_mul(hz)
        .saturating_add(NANOS_PER_SECOND - 1)
        / NANOS_PER_SECOND;
    Ok(Some(ticks.clamp(1, u64::MAX as u128) as u64))
}

fn wake_key(root: u64, address: u64, count: usize) -> usize {
    let tids = {
        let mut waiters = WAITERS.lock();
        let mut tids = Vec::new();
        let mut index = 0;
        while index < waiters.len() && tids.len() < count {
            if waiters[index].root == root && waiters[index].address == address {
                tids.push(waiters.remove(index).tid);
            } else {
                index += 1;
            }
        }
        tids
    };
    let count = tids.len();
    for tid in tids {
        scheduler::wake(tid);
    }
    count
}

pub fn wake_address(address: u64, count: usize) -> usize {
    let Some((root, address)) = key(address) else {
        return 0;
    };
    wake_key(root, address, count)
}

pub fn remove_waiter(tid: u64) {
    WAITERS.lock().retain(|waiter| waiter.tid != tid);
}

fn wait(root: u64, address: u64, expected: u32, timeout: Option<u64>) -> i64 {
    if timeout == Some(0) {
        return syscall::ETIMEDOUT;
    }
    let interrupts_were_enabled = cpu::interrupts_enabled();
    cpu::disable_interrupts();
    let started = crate::pit::ticks();
    let tid = scheduler::current_id();
    let waiter = Waiter { root, address, tid };
    {
        let mut waiters = WAITERS.lock();
        match read_word(address) {
            Ok(value) if value == expected => {}
            Ok(_) => {
                drop(waiters);
                if interrupts_were_enabled {
                    cpu::enable_interrupts();
                }
                return syscall::EAGAIN;
            }
            Err(error) => {
                drop(waiters);
                if interrupts_were_enabled {
                    cpu::enable_interrupts();
                }
                return error;
            }
        }
        waiters.push(waiter);
        scheduler::prepare_current_block(timeout);
    }
    scheduler::reschedule_current();
    WAITERS.lock().retain(|candidate| candidate.tid != tid);
    if interrupts_were_enabled {
        cpu::enable_interrupts();
    }
    if scheduler::has_pending_signal() {
        return syscall::EINTR;
    }
    if timeout.is_some_and(|ticks| crate::pit::ticks().saturating_sub(started) >= ticks) {
        return syscall::ETIMEDOUT;
    }
    0
}

pub fn sys_futex(
    address: u64,
    operation: u64,
    value: u64,
    timeout_or_requeue: u64,
    address2: u64,
    _value3: u64,
) -> i64 {
    if !address.is_multiple_of(4) {
        return syscall::EINVAL;
    }
    let command = operation & !(FUTEX_PRIVATE_FLAG | FUTEX_CLOCK_REALTIME);
    if operation & !(0x7f | FUTEX_PRIVATE_FLAG | FUTEX_CLOCK_REALTIME) != 0 {
        return syscall::EINVAL;
    }
    let Some((root, address)) = key(address) else {
        return syscall::EFAULT;
    };
    match command {
        FUTEX_WAIT => {
            if let Err(error) = read_word(address) {
                return error;
            }
            let timeout = match timeout_ticks(timeout_or_requeue) {
                Ok(timeout) => timeout,
                Err(error) => return error,
            };
            wait(root, address, value as u32, timeout)
        }
        FUTEX_WAKE => {
            if let Err(error) = read_word(address) {
                return error;
            }
            wake_key(root, address, value.min(usize::MAX as u64) as usize) as i64
        }
        FUTEX_REQUEUE => {
            if !address2.is_multiple_of(4) {
                return syscall::EINVAL;
            }
            if read_word(address2).is_err() {
                return syscall::EFAULT;
            }
            let Some((target_root, target_address)) = key(address2) else {
                return syscall::EFAULT;
            };
            if target_root != root {
                return syscall::EINVAL;
            }
            let (woken, moved) = {
                let mut waiters = WAITERS.lock();
                let mut tids = Vec::new();
                let mut index = 0;
                while index < waiters.len() && tids.len() < value as usize {
                    if waiters[index].root == root && waiters[index].address == address {
                        tids.push(waiters.remove(index).tid);
                    } else {
                        index += 1;
                    }
                }
                let mut moved = 0usize;
                for waiter in waiters.iter_mut() {
                    if moved >= timeout_or_requeue as usize {
                        break;
                    }
                    if waiter.root == root && waiter.address == address {
                        waiter.address = target_address;
                        moved += 1;
                    }
                }
                (tids, moved)
            };
            let count = woken.len() + moved;
            for tid in woken {
                scheduler::wake(tid);
            }
            count as i64
        }
        _ => syscall::ENOSYS,
    }
}
