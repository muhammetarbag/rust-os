#![no_std]
#![no_main]

use userland::{close, entry, exit, fork, pipe, println, read, waitpid, write};

fn parse_u64(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.bytes().try_fold(0u64, |value, digit| value.checked_mul(10)?.checked_add((digit - b'0') as u64))
}

/// İki süreç bir sayacı borularla gidip getirir: her adım bloklanma, uyandırma ve bağlam değişimi demektir.
fn pingpong(rounds: u64) -> i32 {
    let mut forward = [0i32; 2];
    let mut back = [0i32; 2];
    if pipe(&mut forward) < 0 || pipe(&mut back) < 0 {
        return 1;
    }
    let child = fork();
    if child < 0 {
        return 1;
    }
    let mut value = [0u8; 8];
    let mut errors = 0;
    if child == 0 {
        close(forward[1] as u64);
        close(back[0] as u64);
        for round in 0..rounds {
            if read(forward[0] as u64, &mut value) != 8 || u64::from_le_bytes(value) != round {
                errors = 1;
                break;
            }
            write(back[1] as u64, &value);
        }
        exit(errors);
    }
    close(forward[0] as u64);
    close(back[1] as u64);
    for round in 0..rounds {
        write(forward[1] as u64, &round.to_le_bytes());
        if read(back[0] as u64, &mut value) != 8 || u64::from_le_bytes(value) != round {
            errors = 1;
            break;
        }
    }
    close(forward[1] as u64);
    close(back[0] as u64);
    if waitpid(child as u64) != 0 {
        errors = 1;
    }
    errors
}

/// Kısa ömürlü çocuklar: her çıkış ölü görev bırakır, `reap` yolunu çalıştırır.
fn churn(rounds: u64) -> i32 {
    for _ in 0..rounds {
        let child = fork();
        if child < 0 {
            return 1;
        }
        if child == 0 {
            exit(7);
        }
        if waitpid(child as u64) != 7 {
            return 1;
        }
    }
    0
}

/// Çocuk hemen çıkar, torun ebeveynsiz kalır: bekleyen olmadığı için doğrudan ölü görev olur.
fn orphan(rounds: u64) -> i32 {
    for _ in 0..rounds {
        let child = fork();
        if child < 0 {
            return 1;
        }
        if child == 0 {
            let grandchild = fork();
            if grandchild < 0 {
                exit(1);
            }
            if grandchild == 0 {
                for i in 0..20000 {
                    core::hint::black_box(i);
                }
                exit(0);
            }
            exit(0);
        }
        if waitpid(child as u64) != 0 {
            return 1;
        }
    }
    0
}

/// Zamanlayıcı stresi: `schedstress [işçi] [tur]`. İşçiler sırayla pingpong, churn ve orphan yapar.
fn main(args: &[&str]) -> i32 {
    let workers = args.get(1).and_then(|arg| parse_u64(arg)).unwrap_or(4);
    let rounds = args.get(2).and_then(|arg| parse_u64(arg)).unwrap_or(1000);
    let mut pids = [0i64; 32];
    let workers = workers.min(pids.len() as u64) as usize;
    for (index, slot) in pids.iter_mut().enumerate().take(workers) {
        let pid = fork();
        if pid == 0 {
            exit(match index % 3 {
                0 => pingpong(rounds),
                1 => churn(rounds / 4 + 1),
                _ => orphan(rounds / 4 + 1),
            });
        }
        *slot = pid;
    }
    let mut errors = 0;
    for &pid in pids.iter().take(workers) {
        if pid < 0 || waitpid(pid as u64) != 0 {
            errors += 1;
        }
    }
    println!("schedstress bitti hata={}", errors);
    if errors == 0 { 0 } else { 1 }
}

entry!(main);
