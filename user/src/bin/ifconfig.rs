#![no_std]
#![no_main]

use userland::{entry, netinfo, println};

fn main(_args: &[&str]) -> i32 {
    let Some((mac, ip, gateway)) = netinfo() else {
        println!("ifconfig: ag arabirimi yok");
        return 1;
    };
    println!("eth0  mac {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
    println!("      ip {}.{}.{}.{}  ag gecidi {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3], gateway[0], gateway[1], gateway[2], gateway[3]);
    0
}

entry!(main);
