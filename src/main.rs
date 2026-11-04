#![no_std]
#![no_main]

use core::arch::asm;

const COM1: u16 = 0x3F8;

fn serial_write_byte(byte: u8) {
    unsafe {
        asm!("out dx, al", in("dx") COM1, in("al") byte, options(nomem, nostack, preserves_flags));
    }
}

fn serial_write_str(s: &str) {
    for byte in s.bytes() {
        serial_write_byte(byte);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    serial_write_str("merhaba kernel\n");
    halt_loop()
}

fn halt_loop() -> ! {
    loop {
        unsafe { asm!("hlt", options(nomem, nostack, preserves_flags)) };
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    serial_write_str("PANIC\n");
    halt_loop()
}
