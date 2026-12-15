use core::arch::{asm, global_asm};

use crate::{cpu, gdt, linux, process, scheduler, sysfile};

const MSR_EFER: u32 = 0xC000_0080;
const MSR_STAR: u32 = 0xC000_0081;
const MSR_LSTAR: u32 = 0xC000_0082;
const MSR_SFMASK: u32 = 0xC000_0084;
const EFER_SCE: u64 = 1;
const RFLAGS_IF: u64 = 1 << 9;
const RFLAGS_TF: u64 = 1 << 8;
const RFLAGS_DF: u64 = 1 << 10;

// Numaralar Linux x86_64 ile aynıdır (ileride libc portu için); 400 ve üstü bu OS'a özgüdür.
pub const SYS_READ: u64 = 0;
pub const SYS_WRITE: u64 = 1;
pub const SYS_OPEN: u64 = 2;
pub const SYS_CLOSE: u64 = 3;
pub const SYS_STAT: u64 = 4;
pub const SYS_FSTAT: u64 = 5;
pub const SYS_LSEEK: u64 = 8;
pub const SYS_PIPE: u64 = 22;
pub const SYS_DUP2: u64 = 33;
pub const SYS_GETPID: u64 = 39;
pub const SYS_FORK: u64 = 57;
pub const SYS_EXECVE: u64 = 59;
pub const SYS_EXIT: u64 = 60;
pub const SYS_WAIT4: u64 = 61;
pub const SYS_GETCWD: u64 = 79;
pub const SYS_CHDIR: u64 = 80;
pub const SYS_MKDIR: u64 = 83;
pub const SYS_UNLINK: u64 = 87;
pub const SYS_READDIR: u64 = 400;
pub const SYS_SLEEP: u64 = 401;

pub const EPERM: i64 = -1;
pub const ENOENT: i64 = -2;
pub const ESRCH: i64 = -3;
pub const EINTR: i64 = -4;
pub const ENOTTY: i64 = -25;
pub const EIO: i64 = -5;
pub const EFBIG: i64 = -27;
pub const EBADF: i64 = -9;
pub const ECHILD: i64 = -10;
pub const EAGAIN: i64 = -11;
pub const ENOMEM: i64 = -12;
pub const EACCES: i64 = -13;
pub const EBUSY: i64 = -16;
pub const EXDEV: i64 = -18;
pub const EFAULT: i64 = -14;
pub const EEXIST: i64 = -17;
pub const ENOTDIR: i64 = -20;
pub const EISDIR: i64 = -21;
pub const EINVAL: i64 = -22;
pub const EMFILE: i64 = -24;
pub const ERANGE: i64 = -34;
pub const ENOSPC: i64 = -28;
pub const ESPIPE: i64 = -29;
pub const EROFS: i64 = -30;
pub const EPIPE: i64 = -32;
pub const ENAMETOOLONG: i64 = -36;
pub const ENOSYS: i64 = -38;
pub const ENOTEMPTY: i64 = -39;
pub const ELOOP: i64 = -40;
pub const ENOTSOCK: i64 = -88;
pub const ECONNRESET: i64 = -104;
pub const EISCONN: i64 = -106;
pub const ENOTCONN: i64 = -107;
pub const ECONNREFUSED: i64 = -111;
pub const EMSGSIZE: i64 = -90;
pub const ESOCKTNOSUPPORT: i64 = -94;
pub const EAFNOSUPPORT: i64 = -97;
pub const EADDRINUSE: i64 = -98;
pub const ENODEV: i64 = -19;
pub const ETIMEDOUT: i64 = -110;
pub const EHOSTUNREACH: i64 = -113;

// SYSCALL yığını değiştirmez: kullanıcı rsp'sini kaydedip görevin kernel yığınına geçeriz.
// Her çekirdeğin kendi PerCpu yapısı vardır; swapgs ile GS tabanından erişilir:
// offset 0 = kernel_rsp, offset 8 = user_rsp_scratch.
global_asm!(
    r#"
    .section .text
    .global syscall_entry
    syscall_entry:
        swapgs
        mov gs:[8], rsp
        mov rsp, gs:[0]
        push qword ptr gs:[8]
        push r11
        push rcx
        push rax
        push rbx
        push rbp
        push r12
        push r13
        push r14
        push r15
        push rdi
        push rsi
        push rdx
        push r10
        push r8
        push r9
        call bkl_lock
        mov rdi, rsp
        cld
        call syscall_dispatch

    .global syscall_exit_path
    syscall_exit_path:
        cli
        call bkl_unlock_syscall
        pop r9
        pop r8
        pop r10
        pop rdx
        pop rsi
        pop rdi
        pop r15
        pop r14
        pop r13
        pop r12
        pop rbp
        pop rbx
        pop rax
        pop rcx
        pop r11
        pop rsp
        swapgs
        sysretq

    .global user_start
    user_start:
        call finish_task_switch
        call bkl_raw_lock
        jmp syscall_exit_path
    "#
);

unsafe extern "C" {
    fn syscall_entry();
    #[allow(dead_code)]
    pub fn syscall_exit_path();
    pub fn user_start();
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SyscallFrame {
    pub r9: u64,
    pub r8: u64,
    pub r10: u64,
    pub rdx: u64,
    pub rsi: u64,
    pub rdi: u64,
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub rbp: u64,
    pub rbx: u64,
    pub rax: u64,
    pub rip: u64,
    pub rflags: u64,
    pub user_rsp: u64,
}

impl SyscallFrame {
    /// Ring 3'te `rip` adresinden, `user_rsp` yığınıyla ve kesmeler açık başlayan temiz bir bağlam.
    pub fn user_start(rip: u64, user_rsp: u64) -> Self {
        Self {
            r9: 0,
            r8: 0,
            r10: 0,
            rdx: 0,
            rsi: 0,
            rdi: 0,
            r15: 0,
            r14: 0,
            r13: 0,
            r12: 0,
            rbp: 0,
            rbx: 0,
            rax: 0,
            rip,
            rflags: RFLAGS_IF | 0x2,
            user_rsp,
        }
    }
}

fn write_msr(msr: u32, value: u64) {
    unsafe {
        asm!("wrmsr", in("ecx") msr, in("eax") value as u32, in("edx") (value >> 32) as u32, options(nomem, nostack, preserves_flags))
    };
}

fn read_msr(msr: u32) -> u64 {
    let (low, high): (u32, u32);
    unsafe {
        asm!("rdmsr", in("ecx") msr, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags))
    };
    ((high as u64) << 32) | low as u64
}

pub fn init() {
    // SYSCALL: CS = STAR[47:32], SS = CS + 8. SYSRET (64 bit): CS = STAR[63:48] + 16, SS = STAR[63:48] + 8.
    // GDT düzeni (kernel kod 0x08, kernel veri 0x10, kullanıcı veri 0x18, kullanıcı kod 0x20) buna göre.
    let star = (0x10u64 << 48) | ((gdt::KERNEL_CS as u64) << 32);
    write_msr(MSR_EFER, read_msr(MSR_EFER) | EFER_SCE);
    write_msr(MSR_STAR, star);
    write_msr(MSR_LSTAR, syscall_entry as *const () as usize as u64);
    write_msr(MSR_SFMASK, RFLAGS_IF | RFLAGS_TF | RFLAGS_DF);
}

/// Kullanıcı iş parçacığı yerel depolamasının (TLS) taban adresi; libc `arch_prctl` ile ayarlar.
pub fn write_fs_base(base: u64) {
    write_msr(cpu::MSR_FS_BASE, base);
}

/// Bu göreve ring 3'ten dönüşlerde (kesme, istisna, syscall) kullanılacak kernel yığını.
pub fn set_kernel_stack(top: u64) {
    let cpu_id = crate::smp::current_cpu_id();
    gdt::set_kernel_stack(cpu_id, top);
    unsafe {
        asm!("mov gs:[0], {}", in(reg) top, options(nomem, nostack, preserves_flags));
    }
}

#[unsafe(no_mangle)]
extern "C" fn syscall_dispatch(frame: &mut SyscallFrame) {
    // Giriş kesmeler kapalıyken yapılır; kernel yığınına geçtikten sonra güvenle açabiliriz.
    cpu::enable_interrupts();
    let number = frame.rax;
    let result: i64 = match frame.rax {
        SYS_READ => sysfile::sys_read(frame.rdi, frame.rsi, frame.rdx),
        SYS_WRITE => sysfile::sys_write(frame.rdi, frame.rsi, frame.rdx),
        SYS_OPEN => sysfile::sys_open(frame.rdi, frame.rsi),
        SYS_CLOSE => sysfile::sys_close(frame.rdi),
        SYS_STAT => sysfile::sys_stat(frame.rdi, frame.rsi),
        SYS_FSTAT => sysfile::sys_fstat(frame.rdi, frame.rsi),
        SYS_LSEEK => sysfile::sys_lseek(frame.rdi, frame.rsi, frame.rdx),
        SYS_PIPE => sysfile::sys_pipe(frame.rdi),
        SYS_DUP2 => sysfile::sys_dup2(frame.rdi, frame.rsi),
        SYS_GETCWD => sysfile::sys_getcwd(frame.rdi, frame.rsi),
        SYS_CHDIR => sysfile::sys_chdir(frame.rdi),
        SYS_MKDIR => sysfile::sys_mkdir(frame.rdi),
        SYS_UNLINK => sysfile::sys_unlink(frame.rdi),
        SYS_READDIR => sysfile::sys_readdir(frame.rdi, frame.rsi, frame.rdx, frame.r10),
        SYS_EXIT => scheduler::exit_thread(frame.rdi as i32),
        SYS_GETPID => scheduler::current_pid() as i64,
        SYS_FORK => process::fork(frame),
        SYS_EXECVE => process::exec(frame, frame.rdi, frame.rsi),
        SYS_WAIT4 => process::wait4(frame.rdi as i64, frame.rsi, frame.rdx),
        SYS_SLEEP => {
            let start = crate::pit::ticks();
            scheduler::sleep(frame.rdi);
            if scheduler::has_pending_signal() {
                // Sinyalle bölündü: kalan süre bir sonraki (yeniden başlatılan) çağrıya argüman olur.
                frame.rdi = frame.rdi.saturating_sub(crate::pit::ticks() - start);
                EINTR
            } else {
                0
            }
        }
        _ => linux::handle(frame),
    };
    frame.rax = result as u64;
    // Ring 3'e dönmeden önce bekleyen sinyaller uygulanır (işleyici çağrılır, süreç durdurulur ya da sonlandırılır).
    if scheduler::has_pending_signal() {
        let mut regs = crate::signal::SigRegs::from_syscall(frame);
        crate::signal::deliver_pending(&mut regs, Some((number, result)));
        regs.apply_to_syscall(frame);
    }
}
