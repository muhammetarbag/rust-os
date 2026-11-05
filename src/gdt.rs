use core::arch::asm;
use core::mem::size_of;
use core::ptr;

use crate::smp::MAX_CPUS;

pub const KERNEL_CS: u16 = 0x08;
pub const KERNEL_DS: u16 = 0x10;
const TSS_SELECTOR: u16 = 0x28;

pub const DOUBLE_FAULT_IST_INDEX: u8 = 1;
const STACK_SIZE: usize = 4096 * 5;

#[repr(C, align(16))]
struct Stack([u8; STACK_SIZE]);

impl Stack {
    const fn new() -> Self {
        Self([0; STACK_SIZE])
    }
}

static mut DOUBLE_FAULT_STACKS: [Stack; MAX_CPUS] = [const { Stack::new() }; MAX_CPUS];

#[repr(C, packed)]
struct Tss {
    reserved0: u32,
    rsp: [u64; 3],
    reserved1: u64,
    ist: [u64; 7],
    reserved2: u64,
    reserved3: u16,
    iopb_offset: u16,
}

impl Tss {
    const fn new() -> Self {
        Self {
            reserved0: 0,
            rsp: [0; 3],
            reserved1: 0,
            ist: [0; 7],
            reserved2: 0,
            reserved3: 0,
            iopb_offset: 0,
        }
    }
}

static mut TSS_TABLE: [Tss; MAX_CPUS] = [const { Tss::new() }; MAX_CPUS];

// Sıra: boş, kernel kod, kernel veri, kullanıcı veri, kullanıcı kod, TSS (2 giriş).
// Kullanıcı girişlerinin sırası SYSCALL/SYSRET'in beklediği düzene göredir (M5).
static mut GDT_TABLE: [[u64; 7]; MAX_CPUS] = [const { [0; 7] }; MAX_CPUS];

#[repr(C, packed)]
struct DescriptorTablePointer {
    limit: u16,
    base: u64,
}

fn tss_descriptor(base: u64, limit: u64) -> (u64, u64) {
    let low = (limit & 0xFFFF)
        | ((base & 0xFF_FFFF) << 16)
        | (0x89 << 40) // mevcut, 64-bit TSS (boşta)
        | (((limit >> 16) & 0xF) << 48)
        | (((base >> 24) & 0xFF) << 56);
    let high = base >> 32;
    (low, high)
}

/// Ring 3'ten ring 0'a geçişte (kesme, istisna) CPU'nun kullanacağı yığının tepesi.
pub fn set_kernel_stack(cpu_id: usize, top: u64) {
    assert!(cpu_id < MAX_CPUS);
    unsafe { (&raw mut TSS_TABLE[cpu_id].rsp).cast::<u64>().write_unaligned(top) };
}

pub fn init() {
    init_cpu(0);
}

pub fn init_cpu(cpu_id: usize) {
    assert!(cpu_id < MAX_CPUS);
    unsafe {
        let stack_top = (&raw const DOUBLE_FAULT_STACKS[cpu_id] as u64) + STACK_SIZE as u64;
        ptr::write(
            &raw mut TSS_TABLE[cpu_id],
            Tss {
                reserved0: 0,
                rsp: [0; 3],
                reserved1: 0,
                ist: [stack_top, 0, 0, 0, 0, 0, 0],
                reserved2: 0,
                reserved3: 0,
                iopb_offset: size_of::<Tss>() as u16,
            },
        );

        let (tss_low, tss_high) = tss_descriptor(&raw const TSS_TABLE[cpu_id] as u64, size_of::<Tss>() as u64 - 1);
        ptr::write(
            &raw mut GDT_TABLE[cpu_id],
            [
                0,
                0x00AF_9A00_0000_FFFF, // kernel kod (64-bit, ring 0)
                0x00CF_9200_0000_FFFF, // kernel veri
                0x00CF_F200_0000_FFFF, // kullanıcı veri (ring 3)
                0x00AF_FA00_0000_FFFF, // kullanıcı kod (64-bit, ring 3)
                tss_low,
                tss_high,
            ],
        );

        let pointer = DescriptorTablePointer {
            limit: (size_of::<[u64; 7]>() - 1) as u16,
            base: &raw const GDT_TABLE[cpu_id] as u64,
        };
        asm!("lgdt [{}]", in(reg) &pointer, options(readonly, nostack, preserves_flags));

        // CS yalnızca uzak dönüşle (retfq) yeniden yüklenebilir.
        asm!(
            "push {sel}",
            "lea {tmp}, [rip + 2f]",
            "push {tmp}",
            "retfq",
            "2:",
            sel = in(reg) KERNEL_CS as u64,
            tmp = out(reg) _,
            options(preserves_flags),
        );
        asm!(
            "mov ds, {sel:x}",
            "mov es, {sel:x}",
            "mov ss, {sel:x}",
            sel = in(reg) KERNEL_DS,
            options(nostack, preserves_flags),
        );
        asm!("ltr {sel:x}", sel = in(reg) TSS_SELECTOR, options(nostack, preserves_flags));
    }
}
