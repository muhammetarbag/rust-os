#![no_std]
#![no_main]

use userland::{entry, kill, println};

fn parse(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.bytes().try_fold(0i64, |value, digit| value.checked_mul(10)?.checked_add((digit - b'0') as i64))
}

/// `kill [-SINYAL] PID...` (varsayılan sinyal 15, SIGTERM).
fn main(args: &[&str]) -> i32 {
    let mut signal = 15;
    let mut targets = &args[1.min(args.len())..];
    if let Some(first) = targets.first() {
        if let Some(number) = first.strip_prefix('-') {
            let Some(parsed) = parse(number) else {
                println!("kill: gecersiz sinyal: {}", first);
                return 1;
            };
            signal = parsed;
            targets = &targets[1..];
        }
    }
    if targets.is_empty() {
        println!("kullanim: kill [-SINYAL] PID...");
        return 1;
    }
    let mut status = 0;
    for target in targets {
        let Some(pid) = parse(target) else {
            println!("kill: gecersiz pid: {}", target);
            status = 1;
            continue;
        };
        let result = kill(pid, signal);
        if result < 0 {
            println!("kill: {}: gonderilemedi ({})", pid, result);
            status = 1;
        }
    }
    status
}

entry!(main);
