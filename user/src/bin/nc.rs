#![no_std]
#![no_main]

use userland::{close, entry, fork, kill, println, parse_ipv4, read, shutdown, socket_tcp, connect_tcp, waitpid, write_all, exit};

/// `nc A.B.C.D PORT`: TCP ile bağlanır; stdin'i sokete, soketten gelenleri stdout'a aktarır. Okuma ve yazma aynı anda
/// gerektiğinden (poll yok) iki süreç kullanılır: çocuk stdin -> soket, ebeveyn soket -> stdout.
/// stdin biterse yazma yönü kapatılır (FIN) ve karşı tarafın kapatmasını beklemeye devam edilir.
fn main(args: &[&str]) -> i32 {
    let (Some(ip), Some(port)) = (args.get(1).and_then(|text| parse_ipv4(text)), args.get(2).and_then(|text| text.parse::<u16>().ok())) else {
        println!("kullanim: nc A.B.C.D PORT");
        return 2;
    };
    let fd = socket_tcp();
    if fd < 0 {
        println!("nc: soket acilamadi ({})", fd);
        return 1;
    }
    let fd = fd as u64;
    let result = connect_tcp(fd, ip, port);
    if result < 0 {
        println!("nc: baglanti kurulamadi ({})", result);
        return 1;
    }
    let child = fork();
    if child < 0 {
        println!("nc: fork basarisiz ({})", child);
        return 1;
    }
    let mut buffer = [0u8; 1024];
    if child == 0 {
        loop {
            let count = read(0, &mut buffer);
            if count <= 0 || write_all(fd, &buffer[..count as usize]) < 0 {
                break;
            }
        }
        shutdown(fd, 1);
        exit(0);
    }
    let mut status = 0;
    loop {
        let count = read(fd, &mut buffer);
        if count < 0 {
            println!("nc: okuma hatasi ({})", count);
            status = 1;
            break;
        }
        if count == 0 || write_all(1, &buffer[..count as usize]) < 0 {
            break;
        }
    }
    kill(child, 15);
    waitpid(child as u64);
    close(fd);
    status
}

entry!(main);
