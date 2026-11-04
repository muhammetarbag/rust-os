#![no_std]
#![no_main]

use userland::{entry, println, syscall};

const SYS_KSTACK_TEST: u64 = 408;

/// `kstack [BAYT]`: çekirdek yığınında BAYT kadar özyineleme yapan test çağrısı. BAYT verilmezse (ya da 0 ise)
/// taşana kadar sürer: yığın koruma sayfası çekirdeği "KERNEL YIGINI TASTI" mesajıyla durdurur (yalnızca testler için).
fn main(args: &[&str]) -> i32 {
    let bytes = args.get(1).and_then(|text| text.parse::<u64>().ok()).unwrap_or(0);
    if bytes == 0 {
        println!("kstack: cekirdek yiginini tasiracagim");
    }
    let result = syscall(SYS_KSTACK_TEST, bytes, 0, 0);
    println!("kstack: {} bayt cekirdek yigini kullanildi, donus={}", bytes, result);
    0
}

entry!(main);
