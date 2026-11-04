#![no_std]
#![no_main]

use userland::{entry, exec, exit, fork, getpid, println, waitpid};

static mut VALUE: u64 = 1;

fn main(_args: &[&str]) -> i32 {
    let parent = getpid();
    let child = fork();
    if child < 0 {
        println!("forktest: fork basarisiz: {}", child);
        return 1;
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
        return 2;
    }
    if waitpid(0) >= 0 {
        println!("forktest: beklenen ECHILD gelmedi");
        return 3;
    }

    println!("forktest: exec(/bin/hello)");
    exec("/bin/hello", &["hello", "ek", "arguman"]);
    println!("forktest: exec basarisiz");
    4
}

entry!(main);
