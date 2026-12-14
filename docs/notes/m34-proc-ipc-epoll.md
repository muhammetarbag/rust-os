# `/proc`, yerel IPC ve `epoll` (M34)

Baz commit: `fd2fa38`, dal `roadmap-4-i3`. Değişiklikler commit edilmedi.

## Ne yapıldı

### `/proc` ve süreç metaverisi

Yeni `src/procfs.rs`, `/proc/meminfo`, `uptime`, `cpuinfo`, `mounts`, `self` ve PID başına
`status`, `stat`, `cmdline`, `maps` dosyalarını dinamik üretir. `/proc/self` sembolik bağı
çağıran sürecin PID dizinine çözülür; `readlink` ve `lstat` desteği eklendi. Scheduler,
exec/fork sırasında süreç adı ve argv ile başlangıç tick bilgisini tutar; ELF ve bellek
haritalarından `/proc/<pid>/maps` oluşturulur. `task_snapshot` kilit altındayken yalnızca
kopya alır, metin biçimlendirmesi kilit bırakıldıktan sonra yapılır.

### AF_UNIX ve epoll

`src/unix_sock.rs` pathname üzerinden `SOCK_STREAM` ve `SOCK_DGRAM`, `bind`/`listen`/
`accept`/`connect`, çift yönlü stream, datagram gönderimi, `shutdown`, EOF, `EPIPE` ve
`SIGPIPE` davranışlarını sağlar. `socketpair` şu an `SOCK_STREAM` içindir. Unix soketleri
poll/epoll ile readiness bildirir; stream, datagram okuma, stream yazma ve accept için
`O_NONBLOCK` yolları `EAGAIN` döndürür.

`src/poll.rs` içinde `epoll_create`, `epoll_create1`, `epoll_ctl`, `epoll_wait` ve
`epoll_pwait` eklendi. Linux x86_64 ABI'sindeki packed 12 bayt `epoll_event`, LT, ET ve
ONESHOT desteklenir. Pipe uçlarındaki readiness generation sayaçları, arada gerçekleşen
hazır-değil/hazır geçişlerinin ET taramasında kaybolmasını önler.

### BusyBox ve kabul testi

`tools/build-busybox.sh`, `ps` ve gerekli geniş/uzun çıktı özelliklerini etkinleştirir.
Mevcut ikili `/tmp/rustos-busybox-i2-backup` konumuna yedeklenerek BusyBox yeniden
derlendi. `user/c/ipcdemo.c` ve `tests/ipc_proc_test.py`, `/proc`, `busybox ps`, AF_UNIX,
socketpair, EOF/EPIPE ve pipe/UNIX/TCP epoll akışlarını QEMU üzerinde sınar; test
`tests/run_all.py` listesine eklendi.

## Doğrulama

| Komut | Sonuç |
|---|---|
| `cargo build` | Başarılı |
| `python3 -I tests/ipc_proc_test.py` | Başarılı; geri alım sonrası tekrar da geçti |
| `python3 -I tests/run_all.py` | 26/26 geçti, çıkış kodu 0; kayıtlar `/tmp/rustos-tests` |
| `RACE_SMP=4 RACE_KVM=1 RACE_FEATURES=race-probe RACE_ROUNDS=150 python3 -I tests/smp_race_test.py 2` | 2/2 tur geçti, panik/yakalanan yarış yok |
| `git diff --check` | Başarılı |
| `cargo clippy --all-targets --all-features -- -D warnings` | Başarısız; `no_std` hedefinde `can't find crate for test` ve depodaki birden çok lint uyarısı `-D warnings` nedeniyle derlemeyi durdurdu |

### Negatif deney

Yalnızca deney süresince `EPOLLET` raporlaması devre dışı bırakıldı. `ipc_proc_test.py`
beklendiği gibi çıkış kodu 1 ile düştü: `epoll_et`, `epoll_unix` ve `epoll_tcp` olay
kontrolleri başarısız oldu. Kayıt: `/tmp/rustos-i3-negative.log`. Değişiklik geri alındı;
ardından `cargo build`, `ipc_proc_test.py` ve `git diff --check` tekrar geçti.

## Sınırlar

- Abstract Unix socket adresleri desteklenmiyor. Datagram socketpair ve `SOCK_SEQPACKET`
  de bu kapsamda yok.
- AF_UNIX pathname'leri zayıf referanslı çekirdek içi registry'de tutulur; VFS socket
  inode'u ve unlink semantiği eklenmedi.
- `EPOLLET` tarama tabanlıdır. Hazır olma durumu iki tarama arasında 1→0→1 değişirse,
  pipe dışındaki handle'larda kenar kaybolabilir. ET kullanan uygulama olay başına
  `EAGAIN` alana kadar okumalıdır; ayrıntı ön tasarımın bilinen sapmasıdır.
- `cargo clippy -D warnings` yeşil değildir; lint'lerin tümü için depo taban durumu bu iş
  kapsamında temizlenmedi. `cargo fmt --check` de workspace'teki önceden var olan biçim
  farkları nedeniyle temiz değildi; yeni Rust modülleri ayrı biçimlendirildi.

## Değişiklik kapsamı

`src/procfs.rs`, `src/unix_sock.rs`, `user/c/ipcdemo.c` ve `tests/ipc_proc_test.py` yeni
dosyalardır. Bunların yanında scheduler/process/ELF metadata'sı, VFS/symlink desteği,
socket ve epoll syscall bağlantıları, pipe readiness takibi, BusyBox yapılandırması ve
`tests/run_all.py` güncellendi. Dal `roadmap-4-i3` olarak bırakıldı; commit, merge veya
push yapılmadı.
