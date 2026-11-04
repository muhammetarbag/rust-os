#![no_std]
#![no_main]

use userland::{entry, netinfo, netirq, println};

/// `netirq [on|off]`: ağ kartı kesmesini açar/kapatır ve durumu yazar. Kapalıyken ağ iş parçacığı yalnızca zamanlayıcı
/// vuruşuyla (10 ms'de bir) yoklar; kesme açıkken paket gelir gelmez uyanır (gecikme farkını ölçmek için).
fn main(args: &[&str]) -> i32 {
    let command = match args.get(1).copied() {
        None => 0,
        Some("on") => 1,
        Some("off") => 2,
        Some(_) => {
            println!("kullanim: netirq [on|off]");
            return 2;
        }
    };
    let irq = netirq(command);
    if irq < 0 {
        println!("netirq: basarisiz ({})", irq);
        return 1;
    }
    let count = netinfo().map_or(0, |info| info.interrupts);
    if irq == 0 {
        println!("netirq: kesme hatti yok (yoklama)");
    } else {
        println!("netirq: IRQ {} komut={} alim_kesmesi={}", irq, command, count);
    }
    0
}

entry!(main);
