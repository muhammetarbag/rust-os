use core::arch::{asm, global_asm};
use core::mem::size_of;

use crate::gdt::{DOUBLE_FAULT_IST_INDEX, KERNEL_CS};
use crate::{blockdev, cpu, keyboard, kstack, pic, pit, port, println, process, scheduler, serial, signal, tty, virtio_net};

const VECTOR_COUNT: usize = 256;
const STUB_COUNT: usize = 64; // 0-31 işlemci istisnaları, 32-47 PIC IRQ'ları, 48 LAPIC timer, 49 IPI, 50-63 serbest

pub const IRQ_BASE: u8 = 32;
pub const VECTOR_LAPIC_TIMER: u64 = crate::lapic::VECTOR_LAPIC_TIMER as u64;
pub const VECTOR_IPI_RESCHED: u64 = crate::lapic::VECTOR_IPI_RESCHED as u64;
const VECTOR_BREAKPOINT: u64 = 3;
const VECTOR_DOUBLE_FAULT: u64 = 8;
const VECTOR_GENERAL_PROTECTION: u64 = 13;
const VECTOR_PAGE_FAULT: u64 = 14;
const VECTOR_TIMER: u64 = IRQ_BASE as u64;
const VECTOR_KEYBOARD: u64 = IRQ_BASE as u64 + 1;
const VECTOR_COM1: u64 = IRQ_BASE as u64 + 4;

// Hata kodu olan istisnalar (8, 10-14, 17, 21, 29, 30) için CPU kodu kendisi iter;
// diğerleri için sahte 0 iteriz ki yığın düzeni her vektörde aynı olsun.
global_asm!(
    r#"
    .macro ISR_NOERR vec
    isr_stub_\vec:
        push 0
        push \vec
        jmp isr_common
    .endm

    .macro ISR_ERR vec
    isr_stub_\vec:
        push \vec
        jmp isr_common
    .endm

    .section .text
    .irp vec, 0,1,2,3,4,5,6,7,9,15,16,18,19,20,22,23,24,25,26,27,28,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59,60,61,62,63
        ISR_NOERR \vec
    .endr
    .irp vec, 8,10,11,12,13,14,17,21,29,30
        ISR_ERR \vec
    .endr

    isr_common:
        push rax
        push rbx
        push rcx
        push rdx
        push rsi
        push rdi
        push rbp
        push r8
        push r9
        push r10
        push r11
        push r12
        push r13
        push r14
        push r15
        cmp qword ptr [rsp + 120], 2
        je 4f
        test byte ptr [rsp + 144], 3
        jz 1f
        /* Ring 3 kullanici kipinden geldik: cekirdek GS yukle */
        swapgs
        call bkl_lock
        mov rdi, rsp
        cld
        call interrupt_handler
        cli
        call bkl_unlock_isr
        swapgs
        jmp 2f
    4:
        /* NMI can catch the tiny swapgs-to-iret window, so inspect the active GS base. */
        mov r12d, 0
        mov ecx, 0xC0000101
        rdmsr
        test edx, 0x80000000
        jnz 5f
        swapgs
        mov r12d, 1
    5:
        mov rdi, rsp
        cld
        call interrupt_handler
        test r12d, r12d
        jz 6f
        swapgs
    6:
        jmp 2f
    1:
        /* Ring 0 cekirdek kipinden geldik: zaten cekirdekteyiz, BKL alma, dogrudan isle */
        mov rdi, rsp
        cld
        call interrupt_handler
    2:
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
        iretq

    .global isr_spurious
    isr_spurious:
        iretq

    .section .rodata
    .global isr_stub_table
    isr_stub_table:
    .irp vec, 0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59,60,61,62,63
        .quad isr_stub_\vec
    .endr
    "#
);

unsafe extern "C" {
    static isr_stub_table: [u64; STUB_COUNT];
    fn isr_spurious();
}

#[repr(C)]
#[derive(Debug)]
pub struct InterruptFrame {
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

#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    offset_low: u16,
    selector: u16,
    ist: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_high: u32,
    zero: u32,
}

impl Entry {
    const MISSING: Self = Self {
        offset_low: 0,
        selector: 0,
        ist: 0,
        type_attr: 0,
        offset_mid: 0,
        offset_high: 0,
        zero: 0,
    };

    fn interrupt_gate(handler: u64, ist: u8) -> Self {
        Self {
            offset_low: handler as u16,
            selector: KERNEL_CS,
            ist,
            type_attr: 0x8E, // mevcut, ring 0, 64-bit kesme geçidi
            offset_mid: (handler >> 16) as u16,
            offset_high: (handler >> 32) as u32,
            zero: 0,
        }
    }
}

static mut IDT: [Entry; VECTOR_COUNT] = [Entry::MISSING; VECTOR_COUNT];

#[repr(C, packed)]
struct DescriptorTablePointer {
    limit: u16,
    base: u64,
}

pub fn init() {
    unsafe {
        let idt = (&raw mut IDT).cast::<Entry>();
        for vector in 0..STUB_COUNT {
            let ist = if vector as u64 == VECTOR_DOUBLE_FAULT {
                DOUBLE_FAULT_IST_INDEX
            } else {
                0
            };
            idt.add(vector).write(Entry::interrupt_gate(isr_stub_table[vector], ist));
        }
        idt.add(255).write(Entry::interrupt_gate(isr_spurious as *const () as usize as u64, 0));

        init_cpu();
    }
}

pub fn init_cpu() {
    unsafe {
        let pointer = DescriptorTablePointer {
            limit: (size_of::<[Entry; VECTOR_COUNT]>() - 1) as u16,
            base: &raw const IDT as u64,
        };
        asm!("lidt [{}]", in(reg) &pointer, options(readonly, nostack, preserves_flags));
    }
}

#[unsafe(no_mangle)]
extern "C" fn interrupt_handler(frame: &mut InterruptFrame) {
    if frame.vector == 2 && crate::smp::handle_tlb_nmi() {
        return;
    }

    let fault_address = if frame.vector == VECTOR_PAGE_FAULT {
        cpu::read_cr2()
    } else {
        0
    };
    // Kullanıcı kodunun, fork sonrası paylaşılan (copy-on-write) bir sayfaya yazması hata değildir:
    // sayfa kopyalanır ve komut yeniden denenir. Hata kodu: bit 0 = sayfa mevcut, bit 1 = yazma.
    if frame.vector == VECTOR_PAGE_FAULT && frame.cs & 3 == 3 && frame.error_code & 0b11 == 0b11 && process::handle_copy_on_write_fault(fault_address) {
        return;
    }
    // Eşlenmemiş VMA sayfaları anonim ya da dosya içeriğiyle yüklenir.
    if frame.vector == VECTOR_PAGE_FAULT
        && frame.cs & 3 == 3
        && frame.error_code & 1 == 0
        && process::handle_vma_fault(fault_address, frame.error_code)
    {
        return;
    }
    // Eşli olmayan yığın sayfasına erişim (hata kodu bit 0 = 0): yığın büyür ve komut yeniden denenir.
    if frame.vector == VECTOR_PAGE_FAULT && frame.cs & 3 == 3 && frame.error_code & 1 == 0 && process::handle_stack_growth(fault_address, frame.rsp) {
        return;
    }
    // Kullanıcı programının yaptığı hata kernel'i değil yalnızca o süreci etkiler: sinyal (SIGSEGV...) olarak iletilir;
    // işleyici yoksa süreç sonlandırılır (`user_fault` dönmez).
    if frame.vector < IRQ_BASE as u64 && frame.cs & 3 == 3 {
        process::user_fault(frame.vector, frame.rip, frame.error_code, fault_address);
        deliver_signals(frame);
        return;
    }

    match frame.vector {
        VECTOR_BREAKPOINT => {
            println!("BREAKPOINT rip={:#x}", frame.rip);
        }
        VECTOR_DOUBLE_FAULT => {
            if kstack::is_guard_address(cpu::read_cr2()) || kstack::is_guard_address(frame.rsp) {
                panic!("KERNEL YIGINI TASTI: yigin koruma sayfasina girildi (rsp={:#x}, adres={:#x})", frame.rsp, cpu::read_cr2());
            }
            panic!("DOUBLE FAULT\n{:#x?}", frame);
        }
        VECTOR_GENERAL_PROTECTION => {
            panic!("GENERAL PROTECTION FAULT error_code={:#x}\n{:#x?}", frame.error_code, frame);
        }
        VECTOR_PAGE_FAULT => {
            if kstack::is_guard_address(cpu::read_cr2()) {
                panic!("KERNEL YIGINI TASTI: yigin koruma sayfasina erisildi (rip={:#x}, adres={:#x})", frame.rip, cpu::read_cr2());
            }
            panic!(
                "PAGE FAULT adres={:#x} error_code={:#x}\n{:#x?}",
                cpu::read_cr2(),
                frame.error_code,
                frame
            );
        }
        VECTOR_TIMER => {
            pit::tick();
            pic::end_of_interrupt(frame.vector as u8);
            if !crate::lapic::timer_enabled() {
                scheduler::on_tick();
            }
        }
        VECTOR_LAPIC_TIMER => {
            crate::lapic::eoi();
            let cpu_id = crate::smp::current_cpu_id();
            if cpu_id != 0 {
                crate::smp::record_ap_tick(cpu_id);
            }
            scheduler::on_tick();
        }
        VECTOR_IPI_RESCHED => {
            crate::lapic::eoi();
            scheduler::set_need_resched();
        }
        VECTOR_KEYBOARD => {
            let scancode = unsafe { port::inb(0x60) };
            if let Some(character) = keyboard::translate(scancode) {
                tty::input(character);
            }
            pic::end_of_interrupt(frame.vector as u8);
        }
        VECTOR_COM1 => {
            while let Some(byte) = serial::read_byte() {
                tty::input(byte);
            }
            pic::end_of_interrupt(frame.vector as u8);
        }
        vector if virtio_net::irq_vector() == Some(vector as u8) => {
            virtio_net::handle_interrupt();
            pic::end_of_interrupt(vector as u8);
        }
        vector if blockdev::irq_vector() == Some(vector as u8) => {
            blockdev::handle_interrupt();
            pic::end_of_interrupt(vector as u8);
        }
        vector if vector < IRQ_BASE as u64 => {
            panic!("ISTISNA {} error_code={:#x}\n{:#x?}", vector, frame.error_code, frame);
        }
        vector => {
            println!("beklenmeyen IRQ vektoru {}", vector);
            pic::end_of_interrupt(vector as u8);
        }
    }

    // Zamanlayıcı dışı bir kesme (disk, ağ, klavye, IPI) bir görevi uyandırdıysa hemen yeniden zamanla.
    if frame.vector != VECTOR_TIMER && frame.vector != VECTOR_LAPIC_TIMER && frame.vector >= IRQ_BASE as u64 {
        scheduler::preempt_after_irq();
    }

    // Kullanıcı kodu bu kesmeyle bölündüyse, ring 3'e dönmeden önce bekleyen sinyaller uygulanır.
    if frame.cs & 3 == 3 {
        deliver_signals(frame);
    }
}

impl InterruptFrame {
    fn to_sig_regs(&self) -> signal::SigRegs {
        let mut regs = signal::SigRegs::default();
        regs.r = [
            self.r8, self.r9, self.r10, self.r11, self.r12, self.r13, self.r14, self.r15, self.rdi, self.rsi, self.rbp, self.rbx,
            self.rdx, self.rax, self.rcx,
        ];
        regs.rsp = self.rsp;
        regs.rip = self.rip;
        regs.eflags = self.rflags;
        regs.trapno = self.vector;
        regs.err = self.error_code;
        regs
    }

    fn apply_sig_regs(&mut self, regs: &signal::SigRegs) {
        self.rdi = regs.r[8];
        self.rsi = regs.r[9];
        self.rdx = regs.r[12];
        self.rax = regs.r[13];
        self.rsp = regs.rsp;
        self.rip = regs.rip;
        self.rflags = regs.eflags;
    }
}

/// Ring 3'e `iretq` ile dönmeden önce bekleyen sinyalleri uygular.
fn deliver_signals(frame: &mut InterruptFrame) {
    if scheduler::has_pending_signal() {
        let mut regs = frame.to_sig_regs();
        signal::deliver_pending(&mut regs, None);
        frame.apply_sig_regs(&regs);
    }
}
