#![no_std]
#![no_main]

use userland::{dns_server, entry, parse_server, println, resolve_with};

/// `nslookup AD [SUNUCU[:PORT]]`: A kaydı sorgular. Sunucu verilmezse `/tmp/resolv.conf`, o da yoksa DHCP'nin DNS'i.
fn main(args: &[&str]) -> i32 {
    let Some(name) = args.get(1) else {
        println!("kullanim: nslookup AD [A.B.C.D[:PORT]]");
        return 2;
    };
    let server = match args.get(2) {
        Some(text) => match parse_server(text) {
            Some(server) => server,
            None => {
                println!("nslookup: gecersiz sunucu: {}", text);
                return 2;
            }
        },
        None => match dns_server() {
            Some(server) => server,
            None => {
                println!("nslookup: dns sunucusu yok");
                return 1;
            }
        },
    };
    println!("Sunucu: {}.{}.{}.{}#{}", server.0[0], server.0[1], server.0[2], server.0[3], server.1);
    match resolve_with(name, server) {
        Ok(ip) => {
            println!("Ad: {}", name);
            println!("Adres: {}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]);
            0
        }
        Err(-2) => {
            println!("nslookup: {} bulunamadi", name);
            1
        }
        Err(-110) => {
            println!("nslookup: sunucu yanit vermedi");
            1
        }
        Err(error) => {
            println!("nslookup: hata {}", error);
            1
        }
    }
}

entry!(main);
