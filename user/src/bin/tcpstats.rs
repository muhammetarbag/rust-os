#![no_std]
#![no_main]

use userland::{entry, println, tcpstats};

/// `tcpstats`: TCP yeniden gönderim ve tıkanıklık denetimi sayaçlarını yazar (Reno: hızlı yeniden gönderim, zaman aşımı,
/// ulaşılan en büyük pencere ve son yavaş başlangıç eşiği).
fn main(_args: &[&str]) -> i32 {
    match tcpstats() {
        Some([retransmits, fast, timeouts, peak_cwnd, ssthresh]) => {
            println!("yeniden_gonderim={} hizli={} zaman_asimi={} en_buyuk_cwnd={} son_ssthresh={}", retransmits, fast, timeouts, peak_cwnd, ssthresh);
            0
        }
        None => {
            println!("tcpstats: basarisiz");
            1
        }
    }
}

entry!(main);
