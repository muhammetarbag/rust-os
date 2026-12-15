# Yol haritası 4

`docs/roadmap.md` (M0-M9), `docs/roadmap-2.md` (A-F), `docs/roadmap-3.md` (H0-H6) ve ardından M29-M30 (`schedule()` SMP yarışı deneyi, `on_cpu`/`finish_task_switch` düzeltmesi ve portföy README'si) tamamlandı.

Bu dosya `rust-os`'u tek Büyük Çekirdek Kilitli (BKL) ve tek iş parçacıklı eğitim çekirdeğinden çok iş parçacıklı, ince taneli kilitli, etkileşimli ve dinamik bağlayabilen bir Unix benzeri sisteme taşıyan sıradaki yolu tutar (`I0`-`I7`, kilometre taşı notları `docs/notes/m31-*.md` ve sonrası).

Çalışma biçimi aynı: küçük adımlar, gerçek karşı tarafla test, testi bilerek bozup düştüğünü görme, `docs/notes/` altına not, README ve yol haritası güncelleme. `main` dalına merge, push, geri dönüşsüz silme ve sistem paketi kurulumu kullanıcıya sorulur. Devir için mimari ve temel kurallar `docs/roadmap-2.md` bölüm 2-3 ile `README.md` mimari tablosundadır.

## Sıra ve gerekçe

| # | Madde | Neden bu sırada |
|---|---|---|
| I0 | Depo temizliği, ortam sabitleme ve temel ölçüm | Ana dizinde `third_party/` yok (`.claude/worktrees/m0-boot/third_party` altında kaldı), 3 eski worktree duruyor ve toolchain sürümü kaymış; yeni kod yazmadan önce `main` üzerinde 23/23 yeşil taban ve SMP 1/2/4 süre ölçümü şart. |
| I1 | VMA tablosu, gerçek `mprotect` ve dosya destekli `mmap` | `README.md`'deki açık güvenlik ve doğruluk hatası (`mprotect` COW korumasını delebiliyor) kapanır; gerçek VMA yönetimi sonraki iş parçacığı ve dinamik bağlama adımlarının önkoşuludur. |
| I2 | `termios`, ANSI/VT100 konsol ve PTY (`/dev/ptmx`, `/dev/pts/N`) | Mevcut TTY sabit satır kipinde ve `fbcon` sabit renk/imleçsiz; ham kip ve PTY eklenince `busybox vi` gibi tam ekran programlar ve uzak kabuk (SSH) yolu açılır. |
| I3 | `/proc` dosya sistemi, `AF_UNIX` soketleri ve `epoll` | Çekirdek içi durumu 400+ özel çağrı yerine standart Linux `/proc` arayüzüne taşır (`busybox ps`/`top`), yerel IPC (`AF_UNIX`/`socketpair`) ve modern olay döngüsü (`epoll`) ekler. |
| I4 | POSIX iş parçacıkları (`clone`), `Task`-başına TLS ve `futex` | `UserMemory`/`AddressSpace`/`FdTable` paylaşımı ve `futex` ile yamalanmamış musl `pthread` çok çekirdekte paralel çalışır; BKL sökülmeden önce paylaşımlı nesne sınırlarını netleştirir. |
| I5 | BKL'nin sökülmesi ve SMP ölçekleme (`I5a`/`I5b`/`I5c`) | Çekirdeğin en büyük mimari darboğazı; `I1`-`I4` ile nesne kilitleri oturduktan sonra 3 aşamada kaldırılır ve SMP 4 yavaşlığı ölçümle çözülür. |
| I6 | Çökme güvenli ext2 günlüğü (WAL), ağ TX kesmesi ve TCP SACK | `README.md`'de kayıtlı kalan depolama ve ağ eksiklerini kapatır: güç kesintisinde metadata bütünlüğü, kesmeli ağ gönderimi, SACK ve DNS TCP yedeği. |
| I7 | Dinamik bağlama (`PT_INTERP`, `ld-musl`) ve gerçek dünya finali | `I1`-`I6`'nın tamamını tek hedefle sınar: dinamik ELF + `.so` yükleme ve gerçek bir dış program (öncelikli hedef: Dropbear SSH ile ana makineden OS'a `ssh`, alternatif: SQLite/Lua). |

## I0. Depo temizliği, ortam sabitleme ve temel ölçüm  <- BİTTİ (2026-12-14; `docs/notes/m31-ortam-ve-smp-olcum.md`, `docs/olcumler/rustos-m31-olcum.log`)

- Kullanıcı onayıyla `main` dalına çoktan girmiş 3 eski worktree'nin (`.claude/worktrees/m0-boot`, `smp-fix`, `smp-race`) kaldırılması ve `third_party/` (`musl`, `tcc-root`, `busybox`) dizininin ana depo köküne alınması.
- Rust toolchain ile `x86_64-unknown-none` hedefinin sabitlenmesi (`run.sh` ek ortam değişkeni hilesi olmadan tek komutla derlemeli).
- `python3 -I tests/run_all.py` tam koşusu (23/23).
- `schedtest.rs:64` düzeltmesi sonrası `tests/smp_race_test.py` (SMP 4 KVM, 8+ açılış) temel ölçümü ve M29/M30'dan kalan "SMP 4 neden SMP 1'den yavaş?" sorusunun ilk profil tablosu (SMP 1, 2 ve 4 açılış ile `schedstress` süreleri).
- **Bitti ölçütü:** Ana dizinde `tests/run_all.py` 23/23 geçer, `tests/smp_race_test.py` 0 panik verir ve SMP 1/2/4 taban ölçümleri `docs/notes/m31-*.md` içine işlenir.

## I1. VMA tablosu, gerçek `mprotect` ve dosya destekli `mmap`  <- BİTTİ (2026-12-14; `docs/notes/m32-vma-mprotect-mmap.md`, `tests/mmap_test.py`)

- `src/scheduler.rs` (`UserMemory`) içinde yalnızca `mmap_next` ilerleten yapı yerine sıralı `Vec<Vma>` (aralık `[start, end)`, `prot`, `flags`, isteğe bağlı `file + offset`) tablosu; `sys_munmap` aralık böler ve boşalan adres aralıkları yeniden kullanılır.
- `src/linux.rs` (`sys_mprotect`) ve `src/vmm.rs` COW etkileşiminin düzeltilmesi: COW paylaşımındaki sayfa `PROT_READ` yapılırsa yazmada COW kopyası değil `SIGSEGV` üretir; paylaşımlı sayfa `PROT_READ|PROT_WRITE` yapıldığında doğrudan `WRITABLE` açılmaz, COW durumunu korur. İzin değişikliği sonrası `smp::tlb_shootdown` ile çok çekirdek tutarlılığı sağlanır.
- `sys_mmap` dosya destekli eşleme (`MAP_PRIVATE`, talep üzerine sayfa yükleme / demand paging; `tarfs`, `ramfs`, `ext2` dosyaları).
- **Bitti ölçütü:** `tests/mmap_test.py` COW + `mprotect` korumasını, `munmap` sonrası yeniden tahsisi, dosya destekli `MAP_PRIVATE` okuma/yazma yalıtımını ve `meminfo` ile 0 çerçeve sızıntısını doğrular; `tests/run_all.py` firesiz geçer.

## I2. `termios`, ANSI/VT100 konsol ve PTY  <- BİTTİ (2026-12-14; `docs/notes/m33-termios-ansi-pty.md`, `tests/tty_test.py`)

- `src/tty.rs` ve `src/linux.rs` (`sys_ioctl`): `TCGETS`, `TCSETS`, `TCSETSW`, `TCSETSF`, `TIOCSWINSZ`, `TIOCGPGRP`/`TIOCSPGRP`; kurallı (canonical) ve ham (raw) kip, `ECHO`, `ISIG`, `VMIN`/`VTIME`, pencere boyutu değişiminde `SIGWINCH`.
- `src/fbcon.rs`: 16 renk ile temel ANSI/CSI kaçış dizileri (`\x1b[...m`, imleç taşıma `H`/`A`/`B`/`C`/`D`, ekran ve satır temizleme `J`/`K`) ve görünür imleç.
- `src/devfs.rs` ve yeni `src/pty.rs`: `/dev/tty`, `/dev/ptmx` ve `/dev/pts/N` (master/slave PTY çifti, `TIOCGPTN`, `TIOCSPTLCK`) ve `poll`/`select` entegrasyonu.
- **Bitti ölçütü:** `tests/tty_test.py` ham kipte tek bayt okumayı, `busybox vi` ile dosya açıp yazıp `:wq` ile kaydetmeyi, PTY üzerinden çocuk süreç G/Ç ve `SIGWINCH` aktarımını ve `fbcon` kaçış dizilerini doğrular.

## I3. `/proc` dosya sistemi, `AF_UNIX` soketleri ve `epoll` <- BİTTİ (2026-12-14; `docs/notes/m34-proc-ipc-epoll.md`, `tests/ipc_proc_test.py`)

- Yeni `src/procfs.rs` (`/proc` bağlama noktası): `/proc/meminfo`, `/proc/uptime`, `/proc/cpuinfo`, `/proc/mounts`, `/proc/self` sembolik bağı ve süreç başına `/proc/<pid>/status`, `stat`, `cmdline`, `maps`.
- Yeni `src/unix_sock.rs` ve `src/sysnet.rs`: `AF_UNIX` (`SOCK_STREAM` ve `SOCK_DGRAM`), `socketpair`, dosya yoluyla `bind`/`listen`/`accept`/`connect` ve `poll` entegrasyonu.
- `src/poll.rs` ve `src/linux.rs`: `epoll_create1` (291), `epoll_ctl` (233), `epoll_wait` (232), `epoll_pwait` (281); seviye tetiklemeli ve kenar tetiklemeli (`EPOLLET`) kip.
- **Bitti ölçütü:** `tests/ipc_proc_test.py` `busybox ps` ve `/proc/*` çıktılarını, `AF_UNIX` + `socketpair` çift yönlü akış ve `EOF`/`EPIPE` davranışını, `epoll` (boru + `AF_UNIX` + TCP, `EPOLLET` dahil) olay bildirimini doğrular.

## I4. POSIX iş parçacıkları (`clone`), `Task`-başına TLS ve `futex` <- BİTTİ (2026-12-15; `docs/notes/m35-pthread-futex.md`, `tests/pthread_test.py`)

- `src/scheduler.rs`: `fs_base` alanını `UserMemory` içinden `Task` üzerine taşı (her iş parçacığının kendi TLS tabanı olsun); `AddressSpace`, `UserMemory` ve `FdTable` nesnelerini `Arc<Mutex<...>>` (veya paylaşımlı sarmalayıcı) ile iş parçacıkları arasında paylaşılabilir yap; `tgid` (süreç kimliği) ile `tid` (görev kimliği) ayrımı (`getpid` ve `gettid`, `exit` ve `exit_group`).
- `src/linux.rs`: `clone` (56) için `CLONE_VM | CLONE_THREAD | CLONE_FILES | CLONE_SIGHAND | CLONE_SETTLS | CLONE_PARENT_SETTID | CLONE_CHILD_CLEARTID | CLONE_CHILD_SETTID`; `set_tid_address` (218) çıkışta `clear_child_tid` sıfırlaması ve `futex` uyandırması; `futex` (202: `FUTEX_WAIT`, `FUTEX_WAKE`, `FUTEX_PRIVATE_FLAG`, zaman aşımı).
- **Bitti ölçütü:** `tests/pthread_test.py` host'ta musl ile yamalamadan statik derlenmiş 4 iş parçacıklı C `pthread` programını (`pthread_mutex` + `pthread_cond` üretici/tüketici + `pthread_join`) `-smp 2` altında koşar; yarışsız doğru toplamı ve `getcpu` ile paralel yürütmeyi doğrular.

## I5. BKL'nin sökülmesi ve SMP ölçekleme (not: `m36`, test: `tests/smp_scale_test.py` + `tests/smp_race_test.py`)

- **I5a (Profil ve kilit haritası):** BKL tutma/bekleme süresi ve `SCHEDULER` çekişme sayaçları; M29/M30'dan kalan SMP 4 yavaşlığının kök neden analizi ve kesin kilit sırası belgesi (`docs/notes/m36a-kilit-haritasi.md`).
- **I5b (Kademeli BKL çıkarma):** Kendi kilidi olan çağrıları ve alt sistemleri (salt-okunur çağrılar, `futex`, borular, soketler/TCP, VFS/`ext2`/`ramfs`, `Vma`/`AddressSpace`, `FdTable`) BKL dışına al; her grup sonrası tam test ve `tests/smp_race_test.py`.
- **I5c (BKL kaldırma ve CPU başına çalışma kuyruğu):** `src/bkl.rs` giriş noktalarının (`src/syscall.rs`, `src/idt.rs`, `src/signal.rs`, `src/scheduler.rs`) kaldırılması; tek küresel `SCHEDULER` kilidinden CPU başına çalışma kuyruğu ve yük dengelemeye geçiş.
- **Bitti ölçütü:** BKL kapalıyken tüm `tests/run_all.py`, `pthread_test` ve `smp_race_test.py` (SMP 4 KVM, 16/16 temiz, 0 panik) geçer; paralel syscall/G/Ç iş yükünde SMP 4'ün SMP 1'den ölçülebilir biçimde hızlı olduğu sayılarla kanıtlanır.

## I6. Depolama günlüğü (WAL), ağ TX kesmesi ve TCP SACK (not: `m37`, test: `tests/journal_test.py`, `tests/net_tx_test.py`)

- **I6a (ext2 çökme güvenliği):** `src/ext2.rs` içinde geri yazma önbelleği üstüne ön-yazma günlüğü (WAL: ayrılmış sabit günlük alanı; metadata yazımları önce günlüğe yazılıp diske gönderilir, açılışta yarım kalan işlemler kurtarılır).
- **I6b (Ağ TX kesmesi, TCP SACK ve DNS TCP):** `src/virtio_net.rs` gönderim yolunda yoklama (`poll`) döngüsü yerine çoklu TX tanımlayıcısı ve TX tamamlanma kesmesi; `src/tcp.rs` seçici onay (SACK) seçeneği; DNS çözümleyicide `TC` bayrağında TCP yedeği ve `/dev/urandom` (`src/devfs.rs`).
- **Bitti ölçütü:** `tests/journal_test.py` yoğun dosya ve dizin yazımı ortasında QEMU'yu 10 kez `SIGKILL` ile keser, yeniden açılışta kurtarma çalışır ve ana makinede `e2fsck -fn` 10/10 temiz çıkar; `tests/net_tx_test.py` TX kesme sayacını ve `netdrop` kayıplı hatta SACK kazancını gösterir.

## I7. Dinamik bağlama (`PT_INTERP`, `ld-musl`) ve gerçek dünya finali (not: `m38`, test: `tests/dynlink_test.py`)

- **I7a (Dinamik ELF):** `src/elf.rs` ve `src/process.rs` içinde `PT_INTERP` okuma, `/lib/ld-musl-x86_64.so.1` yorumlayıcısını ayrı taban adrese yükleme, `auxv` içine `AT_BASE` ve `AT_ENTRY` ekleme (`AT_PHDR`, `AT_PAGESZ`, `AT_RANDOM` zaten var).
- **I7b (Gerçek dünya sınavı):** Dinamik bağlı musl C programı ve paylaşımlı `.so` kütüphanesi çalıştırma; ardından gerçek bir büyük dış uygulama (öncelikli aday: Dropbear SSH sunucusu ile ana makineden port yönlendirme üzerinden `rust-os`'a `ssh` bağlantısı, TCP + PTY + `poll` + `/dev/urandom` + dinamik bağlama hepsini tek seferde sınar; alternatif: SQLite veya Lua).
- **Bitti ölçütü:** `tests/dynlink_test.py` dinamik bağlı ikili ve `.so` çağrısını doğrular; seçilen gerçek dünya uygulaması (örneğin Dropbear SSH veya SQLite/Lua) ana makineden gerçek karşı tarafla test edilip geçer.

## Kayıt defteri (bitenler)

| Madde | Tarih | Commit | Not |
|---|---|---|---|
| I0 | 2026-12-14 | (git log, `roadmap-4-i0`) | `third_party/` taşıma, 3 worktree temizliği, Rust `1.100.1` + `x86_64-unknown-none`, 23/23 yeşil, SMP 1/2/4 taban ölçümü, 8/8 `race-probe` temiz |
| I1 | 2026-12-14 | (git log, `roadmap-4-i1`) | Sıralı VMA tablosu, COW uyumlu `mprotect` + `PROT_NONE`, dosya destekli `MAP_PRIVATE` demand paging, NMI TLB shootdown + `ONLINE_MASK`; 24/24 test (`smp_test` 105 -> 7 sn), 2/2 SMP 4 `race-probe` temiz |
| I2 | 2026-12-14 | (git log, `roadmap-4-i2`) | 36 bayt `Termios` ABI, canonical/raw kip + `VMIN`/`VTIME`, `O_NONBLOCK`, 16 renk ANSI/VT100 + imleçli `fbcon`, `/dev/ptmx` + `/dev/pts/N` + `/dev/tty` PTY, BusyBox `vi`/`stty`; 25/25 test, 2/2 SMP 4 `race-probe` temiz |
| I3 | 2026-12-14 | (commit yapılmadı; `roadmap-4-i3` çalışma ağacı) | `/proc` süreç ve sistem bilgileri, BusyBox `ps`, AF_UNIX stream/datagram/socketpair, epoll LT/ET/ONESHOT; 26/26 test, I3 kabul testi ve negatif EPOLLET deneyi doğrulandı, 2/2 SMP 4 `race-probe` temiz |
| I4 | 2026-12-15 | (commit yapılmadı; `roadmap-4-i4` çalışma ağacı) | `clone` ile pthread, Task-başına TLS, `tgid`/`tid`, paylaşılan süreç durumu, futex WAIT/WAKE/REQUEUE; 27/27 test, iki negatif deney beklenen şekilde düştü, 2/2 SMP 4 `race-probe` temiz |
