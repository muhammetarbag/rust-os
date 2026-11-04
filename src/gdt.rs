use core::arch::asm;
use core::mem::size_of;
use core::ptr;

pub const KERNEL_CS: u16 = 0x08;
pub const KERNEL_DS: u16 = 0x10;
const TSS_SELECTOR: u16 = 0x28;

pub const DOUBLE_FAULT_IST_INDEX: u8 = 1;
const STACK_SIZE: usize = 4096 * 5;

#[repr(C, align(16))]
struct Stack([u8; STACK_SIZE]);

static mut DOUBLE_FAULT_STACK: Stack = Stack([0; STACK_SIZE]);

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

static mut TSS: Tss = Tss {
    reserved0: 0,
    rsp: [0; 3],
    reserved1: 0,
    ist: [0; 7],
    reserved2: 0,
    reserved3: 0,
    iopb_offset: 0,
};

// Sıra: boş, kernel kod, kernel veri, kullanıcı veri, kullanıcı kod, TSS (2 giriş).
// Kullanıcı girişlerinin sırası SYSCALL/SYSRET'in beklediği düzene göredir (M5).
static mut GDT: [u64; 7] = [0; 7];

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
pub fn set_kernel_stack(top: u64) {
    unsafe { (&raw mut TSS.rsp).cast::<u64>().write_unaligned(top) };
}

pub fn init() {
    unsafe {
        let stack_top = (&raw const DOUBLE_FAULT_STACK as u64) + STACK_SIZE as u64;
        ptr::write(
            &raw mut TSS,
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

        let (tss_low, tss_high) = tss_descriptor(&raw const TSS as u64, size_of::<Tss>() as u64 - 1);
        ptr::write(
            &raw mut GDT,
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
            base: &raw const GDT as u64,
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
