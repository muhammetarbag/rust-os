//! Kullanıcı sinyal işleyicileri: `rt_sigaction`, `rt_sigprocmask`, `rt_sigreturn`, `alarm`, `pause`.
//!
//! Teslim noktası: süreç ring 3'e dönmeden hemen önce (syscall sonu, kullanıcı kodunu bölen kesme/istisna sonu).
//! İşleyici varsa kullanıcı yığınına Linux x86_64 düzeninde bir `rt_sigframe` kurulur ve işleyiciye "dönülür":
//!
//! ```text
//!   düşük adres   frame_addr: dönüş adresi = sa_restorer (musl'un __restore_rt'si: mov eax,15; syscall)
//!                 uc_addr   : ucontext (304 bayt: bayraklar, yığın, mcontext.gregs[23], fpregs işaretçisi, maske)
//!                 info_addr : siginfo (128 bayt)
//!                 fpstate   : fxsave alanı (512 bayt, 16'ya hizalı)
//!   yüksek adres  (kesilen kodun rsp - 128: kırmızı bölge atlanır)
//! ```
//!
//! İşleyici `ret` ile `__restore_rt`'ye döner, o da `rt_sigreturn` çağırır. Kesilen kodun TÜM yazmaçları
//! (rcx ve r11 dahil; `sysret` bunları bozardı) ucontext'ten okunup `iretq` ile geri yüklenir; işleyici
//! ucontext'i değiştirirse (örn. `rip`) kesilen kod oradan devam eder.

use alloc::vec::Vec;
use core::arch::global_asm;

use crate::elf::USER_TOP;
use crate::fpu::FpuState;
use crate::process;
use crate::scheduler::{self, SIG_DFL, SIG_IGN, SIGKILL, SIGSEGV, SIGSTOP, SigAction};
use crate::syscall::{EFAULT, EINTR, EINVAL, SyscallFrame};

pub const SA_RESTORER: u64 = 0x0400_0000;
pub const SA_RESTART: u64 = 0x1000_0000;
pub const SA_NODEFER: u64 = 0x4000_0000;
pub const SA_RESETHAND: u64 = 0x8000_0000;

const UC_SIZE: usize = 304;
const UC_GREGS: usize = 40;
const UC_FPREGS: usize = 224;
const UC_SIGMASK: usize = 296;
const SIGINFO_SIZE: usize = 128;
const FPSTATE_SIZE: usize = 512;
const RED_ZONE: u64 = 128;

// ucontext.mcontext.gregs[] dizinleri (Linux x86_64)
const REG_R8: usize = 0;
const REG_RDI: usize = 8;
const REG_RSI: usize = 9;
const REG_RBP: usize = 10;
const REG_RBX: usize = 11;
const REG_RDX: usize = 12;
const REG_RAX: usize = 13;
const REG_RCX: usize = 14;
const REG_RSP: usize = 15;
const REG_RIP: usize = 16;
const REG_EFL: usize = 17;
const REG_CSGSFS: usize = 18;
const REG_ERR: usize = 19;
const REG_TRAPNO: usize = 20;
const GREG_COUNT: usize = 23;

const USER_CS: u64 = 0x23;
const USER_SS: u64 = 0x1B;
/// Kullanıcının değiştirebileceği bayraklar: CF PF AF ZF SF DF OF. IF her zaman açık.
const USER_EFLAGS_MASK: u64 = 0xCD5;
const RFLAGS_IF: u64 = 0x200;

/// Kesilen kullanıcı bağlamının yazmaçları (syscall ve kesme çerçevesinden bağımsız ortak biçim).
#[derive(Clone, Copy, Default)]
pub struct SigRegs {
    /// `gregs` sırasıyla: r8..r15, rdi, rsi, rbp, rbx, rdx, rax, rcx
    pub r: [u64; 15],
    pub rsp: u64,
    pub rip: u64,
    pub eflags: u64,
    pub trapno: u64,
    pub err: u64,
}

impl SigRegs {
    pub fn from_syscall(f: &SyscallFrame) -> Self {
        let mut regs = Self::default();
        regs.r[REG_R8] = f.r8;
        regs.r[1] = f.r9;
        regs.r[2] = f.r10;
        regs.r[3] = f.rflags; // r11 (syscall bunu rflags ile ezer)
        regs.r[4] = f.r12;
        regs.r[5] = f.r13;
        regs.r[6] = f.r14;
        regs.r[7] = f.r15;
        regs.r[REG_RDI] = f.rdi;
        regs.r[REG_RSI] = f.rsi;
        regs.r[REG_RBP] = f.rbp;
        regs.r[REG_RBX] = f.rbx;
        regs.r[REG_RDX] = f.rdx;
        regs.r[REG_RAX] = f.rax;
        regs.r[REG_RCX] = f.rip; // rcx (syscall bunu dönüş adresiyle ezer)
        regs.rsp = f.user_rsp;
        regs.rip = f.rip;
        regs.eflags = f.rflags;
        regs
    }

    /// İşleyiciye girişte değişen alanları syscall çerçevesine yazar (sysret ile dönülür).
    pub fn apply_to_syscall(&self, f: &mut SyscallFrame) {
        f.rdi = self.r[REG_RDI];
        f.rsi = self.r[REG_RSI];
        f.rdx = self.r[REG_RDX];
        f.rax = self.r[REG_RAX];
        f.rip = self.rip;
        f.user_rsp = self.rsp;
        f.rflags = self.eflags;
    }
}

/// `isr_common`'un geri yükleme sırasıyla aynı düzen (kesme çerçevesi).
#[repr(C)]
struct IretFrame {
    r15: u64,
    r14: u64,
    r13: u64,
    r12: u64,
    r11: u64,
    r10: u64,
    r9: u64,
    r8: u64,
    rbp: u64,
    rdi: u64,
    rsi: u64,
    rdx: u64,
    rcx: u64,
    rbx: u64,
    rax: u64,
    vector: u64,
    error_code: u64,
    rip: u64,
    cs: u64,
    rflags: u64,
    rsp: u64,
    ss: u64,
}

global_asm!(
    r#"
    .section .text
    .global signal_return_asm
    signal_return_asm:
        cli
        mov rsp, rdi
        call bkl_unlock_signal
        pop r15
        pop r14
        pop r13
        pop r12
        pop r11
        pop r10
        pop r9
        pop r8
        pop rbp
        pop rdi
        pop rsi
        pop rdx
        pop rcx
        pop rbx
        pop rax
        add rsp, 16
        swapgs
        iretq
    "#
);

unsafe extern "C" {
    fn signal_return_asm(frame: *const IretFrame) -> !;
}

enum Disposition {
    Ignore,
    Terminate,
    Stop,
    Handler,
}

fn disposition(signal: i32, action: &SigAction) -> Disposition {
    match signal {
        SIGKILL => return Disposition::Terminate,
        SIGSTOP => return Disposition::Stop,
        _ => {}
    }
    match action.handler {
        SIG_IGN => Disposition::Ignore,
        SIG_DFL => {
            if scheduler::default_ignored(signal) {
                Disposition::Ignore
            } else if matches!(signal, 19..=22) {
                Disposition::Stop
            } else {
                Disposition::Terminate
            }
        }
        _ => Disposition::Handler,
    }
}

/// `EINTR` ile kesilince `SA_RESTART` işleyicisinden sonra yeniden başlatılabilen çağrılar (read, write, readv,
/// writev, accept, sendto, recvfrom, wait4, accept4). Uyku çağrıları yeniden başlamaz: `EINTR` döner.
fn restartable(number: u64) -> bool {
    matches!(number, 0 | 1 | 19 | 20 | 43 | 44 | 45 | 61 | 288)
}

/// Kesilen `syscall` komutunu (2 bayt) yeniden çalıştıracak şekilde bağlamı geri sarar.
fn rewind(regs: &mut SigRegs, number: u64) {
    regs.rip -= 2;
    regs.r[REG_RAX] = number;
}

/// Ring 3'e dönmeden önce bekleyen sinyalleri uygular. `syscall`: kesilen bir sistem çağrısı varsa (numara, sonuç).
/// Bir işleyici çağrılacaksa `regs` işleyiciye girecek şekilde değiştirilir (en çok bir işleyici; diğerleri
/// `rt_sigreturn` sonrası teslim edilir).
pub fn deliver_pending(regs: &mut SigRegs, mut syscall: Option<(u64, i64)>) {
    while let Some((signal, action, fault_addr, old_mask)) = scheduler::take_pending_signal() {
        match disposition(signal, &action) {
            Disposition::Ignore => {}
            Disposition::Terminate => scheduler::exit_process(128 + signal),
            Disposition::Stop => {
                // Durdurma kesilen çağrıyı bozmaz: SIGCONT sonrası çağrı baştan çalışır.
                if let Some((number, result)) = syscall.take() {
                    if result == EINTR {
                        rewind(regs, number);
                    }
                }
                scheduler::stop_current(signal);
            }
            Disposition::Handler => {
                if let Some((number, result)) = syscall.take() {
                    if result == EINTR && action.flags & SA_RESTART != 0 && restartable(number) {
                        rewind(regs, number);
                    }
                }
                if setup_frame(regs, signal, &action, fault_addr, old_mask).is_none() {
                    println_fault(signal);
                    scheduler::exit_process(128 + SIGSEGV);
                }
                scheduler::enter_handler(signal, action.flags & SA_NODEFER != 0, action.flags & SA_RESETHAND != 0);
                scheduler::end_suspend(true);
                return;
            }
        }
    }
    scheduler::end_suspend(false);
}

fn println_fault(signal: i32) {
    crate::println!("[surec {}] sinyal {} icin kullanici yigininda cerceve kurulamadi: sonlandirildi", scheduler::current_id(), signal);
}

fn put(buffer: &mut [u8], offset: usize, value: u64) {
    buffer[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

/// Kullanıcı yığınına `rt_sigframe` kurar ve `regs`'i işleyiciye giriş için ayarlar.
fn setup_frame(regs: &mut SigRegs, signal: i32, action: &SigAction, fault_addr: u64, old_mask: u64) -> Option<()> {
    if action.flags & SA_RESTORER == 0 || action.restorer == 0 {
        return None;
    }
    let top = regs.rsp.checked_sub(RED_ZONE)?;
    let fpstate_addr = top.checked_sub(FPSTATE_SIZE as u64)? & !15;
    let info_addr = fpstate_addr.checked_sub(SIGINFO_SIZE as u64)?;
    let uc_addr = info_addr.checked_sub(UC_SIZE as u64)? & !15;
    let frame_addr = uc_addr.checked_sub(8)?; // işleyici girişinde (rsp + 8) 16'ya hizalı olmalı

    // ucontext
    let mut uc = alloc::vec![0u8; UC_SIZE];
    let mut gregs = [0u64; GREG_COUNT];
    gregs[..15].copy_from_slice(&regs.r);
    gregs[REG_RSP] = regs.rsp;
    gregs[REG_RIP] = regs.rip;
    gregs[REG_EFL] = regs.eflags;
    gregs[REG_CSGSFS] = USER_CS;
    gregs[REG_ERR] = regs.err;
    gregs[REG_TRAPNO] = regs.trapno;
    for (index, value) in gregs.iter().enumerate() {
        put(&mut uc, UC_GREGS + index * 8, *value);
    }
    put(&mut uc, UC_FPREGS, fpstate_addr);
    put(&mut uc, UC_SIGMASK, old_mask);

    // siginfo: si_signo, si_errno, si_code; hata sinyallerinde si_addr
    let mut info = alloc::vec![0u8; SIGINFO_SIZE];
    info[0..4].copy_from_slice(&signal.to_le_bytes());
    if matches!(signal, 4 | 7 | 8 | 11) {
        info[8..12].copy_from_slice(&1i32.to_le_bytes()); // SEGV_MAPERR / ILL_ILLOPC / ...
        put(&mut info, 16, fault_addr);
    } else {
        put(&mut info, 16, scheduler::current_id()); // si_pid (yaklaşık: gönderen bilinmiyor)
    }

    // FPU/SSE durumu
    let mut fpu = FpuState::new_default();
    fpu.save();

    process::copy_to_user(frame_addr, &action.restorer.to_le_bytes())?;
    process::copy_to_user(uc_addr, &uc)?;
    process::copy_to_user(info_addr, &info)?;
    process::copy_to_user(fpstate_addr, fpu.as_bytes())?;

    regs.rsp = frame_addr;
    regs.rip = action.handler;
    regs.eflags &= !0x400; // DF temiz (ABI)
    regs.r[REG_RDI] = signal as u64;
    regs.r[REG_RSI] = info_addr;
    regs.r[REG_RDX] = uc_addr;
    regs.r[REG_RAX] = 0;
    Some(())
}

fn read_u64(buffer: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(buffer[offset..offset + 8].try_into().unwrap())
}

/// `rt_sigreturn`: işleyiciden dönüş. `__restore_rt`'nin `syscall`ı geldiğinde `rsp` ucontext'i gösterir.
pub fn sys_sigreturn(frame: &mut SyscallFrame) -> ! {
    let uc_addr = frame.user_rsp;
    let Some(uc) = process::copy_from_user(uc_addr, UC_SIZE as u64) else {
        scheduler::exit_process(128 + SIGSEGV);
    };
    let mut gregs = [0u64; GREG_COUNT];
    for (index, value) in gregs.iter_mut().enumerate() {
        *value = read_u64(&uc, UC_GREGS + index * 8);
    }
    let rip = gregs[REG_RIP];
    let rsp = gregs[REG_RSP];
    if rip >= USER_TOP || rsp >= USER_TOP || rsp == 0 {
        scheduler::exit_process(128 + SIGSEGV); // bozuk bağlam: ring 0'a sızmasın
    }
    let fpregs = read_u64(&uc, UC_FPREGS);
    if fpregs != 0 {
        if let Some(bytes) = process::copy_from_user(fpregs, FPSTATE_SIZE as u64) {
            FpuState::from_bytes(&bytes).restore();
        }
    }
    let _ = scheduler::change_signal_mask(2, read_u64(&uc, UC_SIGMASK));

    let mut regs = SigRegs::default();
    regs.r.copy_from_slice(&gregs[..15]);
    regs.rsp = rsp;
    regs.rip = rip;
    regs.eflags = (gregs[REG_EFL] & USER_EFLAGS_MASK) | RFLAGS_IF | 0x2;
    // İşleyici sırasında maskeli kalan sinyaller (maske geri yüklendi) hemen teslim edilir.
    if scheduler::has_pending_signal() {
        deliver_pending(&mut regs, None);
    }
    let iret = IretFrame {
        r15: regs.r[7],
        r14: regs.r[6],
        r13: regs.r[5],
        r12: regs.r[4],
        r11: regs.r[3],
        r10: regs.r[2],
        r9: regs.r[1],
        r8: regs.r[REG_R8],
        rbp: regs.r[REG_RBP],
        rdi: regs.r[REG_RDI],
        rsi: regs.r[REG_RSI],
        rdx: regs.r[REG_RDX],
        rcx: regs.r[REG_RCX],
        rbx: regs.r[REG_RBX],
        rax: regs.r[REG_RAX],
        vector: 0,
        error_code: 0,
        rip: regs.rip,
        cs: USER_CS,
        rflags: regs.eflags,
        rsp: regs.rsp,
        ss: USER_SS,
    };
    unsafe { signal_return_asm(&iret) }
}

// ---- sistem çağrıları ----

/// `rt_sigaction(sinyal, yeni*, eski*, maske_boyu)`; çekirdek `struct sigaction`: işleyici, bayraklar, restorer, maske.
pub fn sys_rt_sigaction(signal: u64, new: u64, old: u64, size: u64) -> i64 {
    if size != 8 {
        return EINVAL;
    }
    let new_action = if new != 0 {
        let Some(bytes) = process::copy_from_user(new, 32) else {
            return EFAULT;
        };
        let action = SigAction {
            handler: read_u64(&bytes, 0),
            flags: read_u64(&bytes, 8),
            restorer: read_u64(&bytes, 16),
            mask: read_u64(&bytes, 24),
        };
        if action.handler > SIG_IGN && (action.flags & SA_RESTORER == 0 || action.handler >= USER_TOP || action.restorer >= USER_TOP) {
            return EINVAL;
        }
        Some(action)
    } else {
        None
    };
    match scheduler::change_signal_action(signal as i32, new_action) {
        Ok(previous) => {
            if old != 0 {
                let mut bytes = Vec::with_capacity(32);
                for value in [previous.handler, previous.flags, previous.restorer, previous.mask] {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                if process::copy_to_user(old, &bytes).is_none() {
                    return EFAULT;
                }
            }
            0
        }
        Err(error) => error,
    }
}

/// `rt_sigprocmask(nasıl, küme*, eski*, boy)`
pub fn sys_rt_sigprocmask(how: u64, set: u64, old: u64, size: u64) -> i64 {
    if size != 8 {
        return EINVAL;
    }
    let previous = if set != 0 {
        let Some(bytes) = process::copy_from_user(set, 8) else {
            return EFAULT;
        };
        match scheduler::change_signal_mask(how, read_u64(&bytes, 0)) {
            Ok(previous) => previous,
            Err(error) => return error,
        }
    } else {
        scheduler::signal_mask()
    };
    if old != 0 && process::copy_to_user(old, &previous.to_le_bytes()).is_none() {
        return EFAULT;
    }
    0
}

pub fn sys_alarm(seconds: u64) -> i64 {
    let (remaining, _) = scheduler::set_timer(seconds.saturating_mul(100), 0);
    remaining.div_ceil(100) as i64
}

/// `timeval` (saniye, mikrosaniye) → vuruş (10 ms); sıfırdan büyük ama bir vuruştan küçük süre 1 vuruş olur.
fn timeval_to_ticks(bytes: &[u8]) -> u64 {
    let seconds = read_u64(bytes, 0);
    let micros = read_u64(bytes, 8);
    let ticks = seconds.saturating_mul(100).saturating_add(micros / 10_000);
    if ticks == 0 && micros > 0 { 1 } else { ticks }
}

fn ticks_to_timeval(ticks: u64) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&(ticks / 100).to_le_bytes());
    bytes[8..].copy_from_slice(&((ticks % 100) * 10_000).to_le_bytes());
    bytes
}

/// `setitimer(nedir, yeni*, eski*)`: yalnızca ITIMER_REAL (0). `struct itimerval` = { interval, value } (iki timeval).
pub fn sys_setitimer(which: u64, new: u64, old: u64) -> i64 {
    if which != 0 {
        return EINVAL;
    }
    let (remaining, interval) = if new != 0 {
        let Some(bytes) = process::copy_from_user(new, 32) else {
            return EFAULT;
        };
        scheduler::set_timer(timeval_to_ticks(&bytes[16..32]), timeval_to_ticks(&bytes[..16]))
    } else {
        let (remaining, interval) = scheduler::set_timer(0, 0);
        // Yalnızca sorgu: değeri geri koy
        scheduler::set_timer(remaining, interval);
        (remaining, interval)
    };
    if old != 0 {
        let mut bytes = Vec::with_capacity(32);
        bytes.extend_from_slice(&ticks_to_timeval(interval));
        bytes.extend_from_slice(&ticks_to_timeval(remaining));
        if process::copy_to_user(old, &bytes).is_none() {
            return EFAULT;
        }
    }
    0
}

/// `rt_sigsuspend(maske*, 8)`: maskeyi geçici değiştirip bir sinyal gelene kadar uyur; her zaman `EINTR` ile döner.
/// Özgün maske, işleyiciden `rt_sigreturn` ile dönülünce (ya da sinyal yok sayılırsa hemen) geri yüklenir.
pub fn sys_rt_sigsuspend(set: u64, size: u64) -> i64 {
    if size != 8 {
        return EINVAL;
    }
    let Some(bytes) = process::copy_from_user(set, 8) else {
        return EFAULT;
    };
    scheduler::begin_suspend(read_u64(&bytes, 0));
    while !scheduler::has_pending_signal() {
        scheduler::sleep(100_000);
    }
    EINTR
}

/// `pause`: bir sinyal gelene kadar uyur; her zaman `EINTR` ile döner.
pub fn sys_pause() -> i64 {
    while !scheduler::has_pending_signal() {
        scheduler::sleep(100_000);
    }
    EINTR
}
