#![no_std]
#![no_main]

use userland::{entry, println, syscall};

const SYS_CPUINFO: u64 = 410;

/// `cpuinfo`: çekirdek sayısı, çalışan ek çekirdek (AP) sayısı ve AP'lerin nabız sayacı. İki çağrı arasında nabız
/// artıyorsa ek çekirdek gerçekten kod çalıştırıyordur.
fn main(_args: &[&str]) -> i32 {
    let mut data = [0u8; 24];
    if syscall(SYS_CPUINFO, data.as_mut_ptr() as u64, 0, 0) < 0 {
        println!("cpuinfo: basarisiz");
        return 1;
    }
    let total = u64::from_le_bytes(data[..8].try_into().unwrap());
    let online = u64::from_le_bytes(data[8..16].try_into().unwrap());
    let heartbeat = u64::from_le_bytes(data[16..].try_into().unwrap());
    println!("cekirdek={} calisan_ap={} nabiz={}", total, online, heartbeat);
    0
}

entry!(main);
