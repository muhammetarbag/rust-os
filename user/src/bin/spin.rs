#![no_std]
#![no_main]

use core::sync::atomic::{AtomicU64, Ordering};
use userland::{entry, println};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Kullanıcı modunda sonsuz döner (hiç sistem çağrısı yapmaz); Ctrl-C/kill ile durdurulmalı.
fn main(_args: &[&str]) -> i32 {
    println!("spin: donuyorum (Ctrl-C ile durdur)");
    loop {
        COUNTER.fetch_add(1, Ordering::Relaxed);
    }
}

entry!(main);
