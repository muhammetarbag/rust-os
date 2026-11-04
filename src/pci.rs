use crate::port::{inl, outl};

const CONFIG_ADDRESS: u16 = 0xCF8;
const CONFIG_DATA: u16 = 0xCFC;

#[derive(Clone, Copy)]
pub struct Device {
    pub bus: u8,
    pub slot: u8,
    pub function: u8,
}

fn address(bus: u8, slot: u8, function: u8, offset: u8) -> u32 {
    0x8000_0000 | (bus as u32) << 16 | (slot as u32) << 11 | (function as u32) << 8 | (offset & 0xFC) as u32
}

pub fn read32(bus: u8, slot: u8, function: u8, offset: u8) -> u32 {
    unsafe {
        outl(CONFIG_ADDRESS, address(bus, slot, function, offset));
        inl(CONFIG_DATA)
    }
}

pub fn write32(bus: u8, slot: u8, function: u8, offset: u8, value: u32) {
    unsafe {
        outl(CONFIG_ADDRESS, address(bus, slot, function, offset));
        outl(CONFIG_DATA, value);
    }
}

/// Verilen satıcı/aygıt kimliğiyle ilk eşleşen PCI aygıtını arar (ilk birkaç yol, tüm slot ve işlevler).
pub fn find(vendor: u16, device: u16) -> Option<Device> {
    for bus in 0..4u8 {
        for slot in 0..32u8 {
            for function in 0..8u8 {
                let id = read32(bus, slot, function, 0);
                if id & 0xFFFF == 0xFFFF {
                    if function == 0 {
                        break; // aygıt yok
                    }
                    continue;
                }
                if (id & 0xFFFF) as u16 == vendor && (id >> 16) as u16 == device {
                    return Some(Device {
                        bus,
                        slot,
                        function,
                    });
                }
            }
        }
    }
    None
}

impl Device {
    pub fn bar(&self, index: u8) -> u32 {
        read32(self.bus, self.slot, self.function, 0x10 + index * 4)
    }

    /// PCI yapılandırma alanındaki "kesme hattı" (0x3C, düşük bayt): aygıtın INTx kesmesinin PIC'te bağlandığı IRQ.
    /// Aygıt yazılım tarafından atanmadıysa 0 ya da 0xFF olabilir.
    pub fn interrupt_line(&self) -> u8 {
        (read32(self.bus, self.slot, self.function, 0x3C) & 0xFF) as u8
    }

    /// G/Ç alanı (bit 0) ve veriyolu yöneticiliği (bit 2, DMA için) açılır.
    pub fn enable_io_and_bus_master(&self) {
        let command = read32(self.bus, self.slot, self.function, 0x04);
        write32(self.bus, self.slot, self.function, 0x04, command | 0b101);
    }
}
