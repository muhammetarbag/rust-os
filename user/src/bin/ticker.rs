#![no_std]
#![no_main]

use userland::{entry, println, sleep};

/// `ticker SAYI [ARALIK]`: her ARALIK vuruşta (varsayılan 30 = 0,3 sn) "tik N" yazar. İş denetimi testleri
/// (Ctrl-Z, bg, fg, SIGSTOP/SIGCONT) çalışıp çalışmadığını bu çıktıdan anlar.
fn main(args: &[&str]) -> i32 {
    let count = args.get(1).and_then(|text| text.parse::<u64>().ok()).unwrap_or(10);
    let interval = args.get(2).and_then(|text| text.parse::<u64>().ok()).unwrap_or(30);
    for number in 1..=count {
        println!("tik {}", number);
        sleep(interval);
    }
    0
}

entry!(main);
