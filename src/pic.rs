use crate::idt::IRQ_BASE;
use crate::port::{io_wait, outb};

const PIC1_COMMAND: u16 = 0x20;
const PIC1_DATA: u16 = 0x21;
const PIC2_COMMAND: u16 = 0xA0;
const PIC2_DATA: u16 = 0xA1;
const END_OF_INTERRUPT: u8 = 0x20;

/// İki PIC'i IRQ'lar işlemci istisnalarıyla (0-31) çakışmasın diye 32-47'ye taşır.
/// Yalnızca IRQ0 (zamanlayıcı) ve IRQ1 (klavye) açık bırakılır.
pub fn init() {
    unsafe {
        outb(PIC1_COMMAND, 0x11); // başlatma: ICW4 gelecek
        io_wait();
        outb(PIC2_COMMAND, 0x11);
        io_wait();
        outb(PIC1_DATA, IRQ_BASE); // ana PIC vektör ofseti
        io_wait();
        outb(PIC2_DATA, IRQ_BASE + 8); // bağımlı PIC vektör ofseti
        io_wait();
        outb(PIC1_DATA, 4); // bağımlı PIC, IRQ2'ye bağlı
        io_wait();
        outb(PIC2_DATA, 2); // bağımlı PIC'in kademe kimliği
        io_wait();
        outb(PIC1_DATA, 0x01); // 8086 modu
        io_wait();
        outb(PIC2_DATA, 0x01);
        io_wait();
        outb(PIC1_DATA, 0b1111_1100);
        outb(PIC2_DATA, 0xFF);
    }
}

pub fn end_of_interrupt(vector: u8) {
    unsafe {
        if vector >= IRQ_BASE + 8 {
            outb(PIC2_COMMAND, END_OF_INTERRUPT);
        }
        outb(PIC1_COMMAND, END_OF_INTERRUPT);
    }
}
