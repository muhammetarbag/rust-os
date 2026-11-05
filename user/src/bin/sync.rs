#![no_std]
#![no_main]

use userland::{entry, println, sync};

/// `sync`: önbellekteki (geri yazma) bekleyen disk yazmalarını diske iter.
fn main(_args: &[&str]) -> i32 {
    let result = sync();
    if result < 0 {
        println!("sync: basarisiz ({})", result);
        return 1;
    }
    0
}

entry!(main);
