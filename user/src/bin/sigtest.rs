#![no_std]
#![no_main]

use userland::{close, entry, exit, fork, kill, pipe, println, read, setpgid, sleep, waitpid};

const ESRCH: i64 = -3;

/// Her adımda koşul sağlanmazsa adım numarasıyla çıkar.
macro_rules! ensure {
    ($step:expr, $cond:expr) => {
        if !$cond {
            println!("sigtest: adim {} basarisiz: {}", $step, stringify!($cond));
            return $step;
        }
    };
}

fn main(_args: &[&str]) -> i32 {
    // 1) Kullanıcı modunda sonsuz dönen çocuk (hiç syscall yapmaz): kesme dönüşünde sonlandırılır
    let child = fork();
    if child == 0 {
        loop {}
    }
    sleep(5);
    ensure!(1, kill(child, 15) == 0);
    ensure!(2, waitpid(child as u64) == 128 + 15);

    // 2) Uyuyan çocuk: uyandırılıp sonlandırılır
    let child = fork();
    if child == 0 {
        sleep(100_000);
        exit(0);
    }
    sleep(5);
    ensure!(3, kill(child, 9) == 0);
    ensure!(4, waitpid(child as u64) == 128 + 9);

    // 3) Boruda okumak için bekleyen çocuk (yazma ucu açık kaldığı için sonsuza dek bloklanırdı)
    let mut fds = [0i32; 2];
    ensure!(5, pipe(&mut fds) == 0);
    let child = fork();
    if child == 0 {
        let mut buffer = [0u8; 8];
        read(fds[0] as u64, &mut buffer);
        exit(0);
    }
    sleep(5);
    ensure!(6, kill(child, 2) == 0);
    ensure!(7, waitpid(child as u64) == 128 + 2);
    close(fds[0] as u64);
    close(fds[1] as u64);

    // 4) Süreç grubu: tek kill iki sürece birden gider
    let first = fork();
    if first == 0 {
        setpgid(0, 0);
        loop {}
    }
    setpgid(first as u64, 0);
    let second = fork();
    if second == 0 {
        setpgid(0, first as u64);
        loop {}
    }
    setpgid(second as u64, first as u64);
    sleep(5);
    ensure!(8, kill(-first, 2) == 0);
    ensure!(9, waitpid(first as u64) == 128 + 2);
    ensure!(10, waitpid(second as u64) == 128 + 2);

    // 5) Olmayan süreç ve var olma denetimi
    ensure!(11, kill(99_999, 15) == ESRCH);
    ensure!(12, kill(first, 0) == ESRCH); // artık yok
    ensure!(13, kill(-77_777, 15) == ESRCH);

    println!("sigtest: tum adimlar basarili");
    0
}

entry!(main);
