#![no_std]
#![no_main]

use userland::{entry, netinfo, println};

fn main(_args: &[&str]) -> i32 {
    let Some(info) = netinfo() else {
        println!("ifconfig: ag arabirimi yok");
        return 1;
    };
    let (mac, ip, gateway, dns, mask) = (info.mac, info.ip, info.gateway, info.dns, info.netmask);
    println!("eth0  mac {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
    println!("      ip {}.{}.{}.{}  maske {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3], mask[0], mask[1], mask[2], mask[3]);
    println!("      ag gecidi {}.{}.{}.{}  dns {}.{}.{}.{}", gateway[0], gateway[1], gateway[2], gateway[3], dns[0], dns[1], dns[2], dns[3]);
    if info.irq != 0 {
        println!("      kesme: IRQ {} ({} alim kesmesi)", info.irq, info.interrupts);
    } else {
        println!("      kesme: yok (yoklama)");
    }
    if info.dhcp {
        println!("      yapilandirma dhcp (kira {} sn)", info.lease);
    } else {
        println!("      yapilandirma sabit (dhcp yaniti yok)");
    }
    0
}

entry!(main);
