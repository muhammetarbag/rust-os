#![no_std]
#![no_main]

use userland::{PollFd, POLLIN, close, connect_tcp, entry, poll, println, read, resolve, shutdown, socket_tcp, write_all};

/// `nc HOST PORT` (HOST: IPv4 ya da DNS adı): TCP ile bağlanır; stdin'i sokete, soketten gelenleri stdout'a aktarır.
/// Tek süreç, `poll` ile ikisini birlikte bekler. stdin biterse yazma yönü kapatılır (FIN) ve karşı tarafın kapatmasını
/// beklemeye devam edilir.
fn main(args: &[&str]) -> i32 {
    let (Some(host), Some(port)) = (args.get(1), args.get(2).and_then(|text| text.parse::<u16>().ok())) else {
        println!("kullanim: nc HOST PORT");
        return 2;
    };
    let ip = match resolve(host) {
        Ok(ip) => ip,
        Err(error) => {
            println!("nc: {} cozumlenemedi ({})", host, error);
            return 1;
        }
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
    let mut buffer = [0u8; 1024];
    let mut stdin_open = true;
    let mut status = 0;
    loop {
        let mut fds = [
            PollFd { fd: fd as i32, events: POLLIN, revents: 0 },
            PollFd { fd: if stdin_open { 0 } else { -1 }, events: POLLIN, revents: 0 },
        ];
        let ready = poll(&mut fds, -1);
        if ready < 0 {
            println!("nc: poll hatasi ({})", ready);
            status = 1;
            break;
        }
        if fds[0].revents != 0 {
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
        if stdin_open && fds[1].revents != 0 {
            let count = read(0, &mut buffer);
            if count <= 0 {
                stdin_open = false;
                shutdown(fd, 1);
            } else if write_all(fd, &buffer[..count as usize]) < 0 {
                break;
            }
        }
    }
    close(fd);
    status
}

entry!(main);
