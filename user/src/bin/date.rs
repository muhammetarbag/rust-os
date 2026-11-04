#![no_std]
#![no_main]

use userland::{civil_from_unix, entry, println, time_now};

/// `date`: RTC'den kurulan duvar saatini UTC olarak yazar.
fn main(_args: &[&str]) -> i32 {
    let seconds = time_now();
    let (year, month, day, hour, minute, second) = civil_from_unix(seconds);
    println!("{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC (unix {})", year, month, day, hour, minute, second, seconds);
    0
}

entry!(main);
