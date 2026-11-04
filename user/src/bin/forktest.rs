#![no_std]
#![no_main]

use userland::{exec, exit, fork, getpid, println, waitpid};

static mut VALUE: u64 = 1;

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    let parent = getpid();
    let child = fork();
    if child < 0 {
        println!("forktest: fork basarisiz: {}", child);
        exit(1);
    }

    if child == 0 {
        // Çocuk kendi kopyasını değiştirir; ebeveynin değeri etkilenmemeli.
        unsafe { VALUE = 99 };
        println!("forktest: cocuk pid={} ebeveyn={} VALUE={}", getpid(), parent, unsafe { VALUE });
        exit(7);
    }

    let code = waitpid(child as u64);
    let value = unsafe { VALUE };
    println!("forktest: ebeveyn, cocuk {} cikis kodu {}, VALUE={}", child, code, value);
    if code != 7 || value != 1 {
        exit(2);
    }
    if waitpid(0) >= 0 {
        println!("forktest: beklenen ECHILD gelmedi");
        exit(3);
    }

    println!("forktest: exec(/bin/hello)");
    exec("/bin/hello");
    println!("forktest: exec basarisiz");
    exit(4)
}
