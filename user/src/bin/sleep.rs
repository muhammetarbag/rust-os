#![no_std]
#![no_main]

use userland::{entry, println, sleep};

fn parse(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.bytes().try_fold(0u64, |value, digit| value.checked_mul(10)?.checked_add((digit - b'0') as u64))
}

/// `sleep SANIYE`: zamanlayıcı 100 Hz olduğundan saniye başına 100 vuruş.
fn main(args: &[&str]) -> i32 {
    let Some(seconds) = args.get(1).and_then(|text| parse(text)) else {
        println!("kullanim: sleep SANIYE");
        return 1;
    };
    sleep(seconds.saturating_mul(100));
    0
}

entry!(main);
