English: [README.md](README.md)
# Rust OS

Rust ile sıfırdan yazılmış, Unix benzeri, x86_64 bir öğrenme işletim sistemi. QEMU/UEFI üzerinde Limine ile açılır.
Amaç ürün değil, bir OS'un nasıl çalıştığını yazarak öğrenmek. Niyet ve yol haritası: `docs/intent/rust-os.md`,
`docs/roadmap.md`; her kilometre taşının "ne yaptık, neden öyle" notu `docs/notes/` altında.

## Neler çalışıyor

Önyükleme, kesmeler, sanal bellek ve heap, öncelikli (preemptive) scheduler, ring 3 süreçleri, `fork`/`exec`/`wait`,
VFS (tar kök dosya sistemi + RAM `/tmp`), borular, TTY ve bir kabuk (`sh`, boru ve yönlendirme),
Linux sistem çağrı uyumluluğu (musl ile derlenmiş statik C programları çalışır) ve OS içinde çalışan bir C derleyicisi (`tcc`).
Kalıcı disk de var: virtio-blk + ext2, `/data` altında (yazma-geçişli blok önbelleğiyle; `diskstat` sayaçları gösterir); `target/disk.img` yeniden başlatmalar arasında korunur.
Çıktı hem seri porta hem ekrandaki yazı konsoluna (framebuffer) gider; giriş seri terminalden ya da PS/2 klavyeden.
`python3 -I tools/screenshot.py "ls /bin"` ekran görüntüsü alır (`target/screen.png`).
Sinyaller tam: `signal`/`sigaction` işleyicileri (musl ile çalışır), maske, `alarm`/`setitimer`, SIGSEGV işleyicisi, SIGPIPE/SIGCHLD.
Ctrl-C çalışan komutu durdurur (ya da programın işleyicisini çağırır), Ctrl-Z durdurur.
Kabukta iş denetimi var: `sleep 10 &`, `jobs`, `fg`, `bg`, Ctrl-Z.
Araçlar: `cp mv touch truncate date ls -l head tail sort uniq tee more` ve satır düzenleyici `ed` (OS içinde C yazıp `tcc` ile derleyebilirsin). Dosya zaman damgaları gerçek saatle (RTC).
`fork` copy-on-write (sayfalar paylaşılır, ilk yazmada kopyalanır).
Ağ var: virtio-net, ARP/IPv4/ICMP/UDP (`ping`, UDP soketleri; QEMU kullanıcı modu ağı, guest 10.0.2.15): `ifconfig`, `ping 10.0.2.2`, `udpecho`, `udpsend`.
TCP de var (el sıkışma, pencere, yeniden gönderim, FIN/RST; `SOCK_STREAM` soketleri): `nc`, `wget http://IP[:PORT]/yol [DOSYA]`, `httpd PORT`, `sum`.
Adres, ağ geçidi ve DNS açılışta DHCP ile öğrenilir; `nslookup AD`, `wget`/`nc`/`ping` ad kabul eder (DNS sunucusu `/tmp/resolv.conf` ile değiştirilebilir).
Çok çekirdek (SMP): CPU başına GDT/TSS, `swapgs` ile bağımsız çekirdek yığınları, Büyük Çekirdek Kilidi (BKL) ile çekirdek koruması, IPI tabanlı TLB shootdown (`VECTOR_IPI_TLB`), asenkron çekirdek çalışma kuyrukları (`workqueue`/`kworker`), bağlam değişiminde kilit devri ve AP üzerinde eşzamanlı Ring 3 görev çalıştırma (`QEMU_EXTRA="-smp 2"`; `spinwork` süreçleri iki çekirdekte paralel ilerler; `cpuinfo` AP nabzını ve zamanlayıcı vuruşlarını gösterir).

## Çalıştırma

```sh
./tools/build-musl.sh   # bir kez: C programları için musl (indirir, derler)
./tools/build-tcc.sh    # bir kez: OS içinde çalışacak tcc
./run.sh                # derler ve QEMU'yu açar; kabuk seri terminalde (çıkmak için: exit)
```

Gerekenler: Rust (stable, `x86_64-unknown-none` hedefi), QEMU, OVMF (`edk2-ovmf`), Limine, `gcc`/`make`/`git`/`curl`.
musl/tcc kurulu değilse `run.sh` onları atlar (yalnızca Rust programlarıyla açılır).

Kabukta denenecekler: `ls /bin`, `echo merhaba | wc`, `tcc -static -o /tmp/hi /usr/share/src/hi.c` sonra `/tmp/hi dunya`.

## Testler

Kernel açılışta kendi kendini sınar (bellek, scheduler, kullanıcı alanı, dosya sistemi, C programları); biri başarısız olursa panic eder.
Uçtan uca testler QEMU'yu seri porttan sürer:

```sh
python3 -I tests/shell_test.py   # kabuk, borular, yönlendirme, C programları
python3 -I tests/script_test.py  # kabuk dili: değişken, $(...), glob, if/for/while, betik dosyası, #!
python3 -I tests/tcc_test.py     # OS içinde tcc ile derleme (musl ve tcc kurulu olmalı)
python3 -I tests/disk_test.py    # kalıcı disk: iki açılış, host'ta e2fsck/debugfs (diski sıfırlar)
python3 -I tests/signal_test.py  # Ctrl-C ve sinyaller
python3 -I tests/jobs_test.py    # arka plan işleri, /dev/null
python3 -I tests/net_test.py     # ağ: ping, UDP (ana makine <-> guest)
python3 -I tests/tcp_test.py     # TCP: wget/nc/httpd, pencere yönetimi, paket kaybı (`netdrop`)
python3 -I tests/loopback_test.py  # loopback (127.0.0.1, kendi adres): ICMP/UDP/TCP, Reno sayaçları, kayıpta yeniden gönderim
python3 -I tests/poll_test.py    # poll/ppoll/select/pselect: borular, TTY, TCP (zaman aşımı ve uyanma süreleri dahil)
python3 -I tests/dhcp_test.py    # DHCP (farklı alt ağ) ve DNS (sahte sunucu), adla bağlanma
python3 -I tests/dhcp_renew_test.py  # DHCP kira yenileme (sahte L2 sunucu): T1 unicast REQUEST, NAK, kira dolması
python3 -I tests/sigh_test.py    # kullanıcı sinyal işleyicileri (musl c-sigdemo)
python3 -I tests/jobctl_test.py  # Ctrl-Z, bg/fg, SIGSTOP/SIGCONT
python3 -I tests/tools_test.py   # dosya araçları, rename/ftruncate, ed + tcc (diski sıfırlar, e2fsck)
python3 -I tests/cache_test.py   # ext2 blok önbelleği: aynı iş yükünde disk istekleri, tutarlılık (diski sıfırlar, e2fsck)
python3 -I tests/stack_test.py   # kullanıcı yığını 8 MiB'a kadar büyür, sınır aşımı SIGSEGV, bellek sızmaz
python3 -I tests/kstack_test.py  # çekirdek yığını koruma sayfası: taşma açık mesajla durur
python3 -I tests/irq_test.py     # ağ kesmesi: aynı ping kesme açık/kapalı (µs hassasiyetli RTT)
python3 -I tests/busybox_test.py  # busybox (./tools/build-busybox.sh): 141 satirlik betik ana makineyle ayni, etkilesimli ash
python3 -I tests/diskirq_test.py  # disk kesmesi: istek başına kesme, G/Ç sırasında CPU başka işe gider (iowork)
python3 -I tests/writeback_test.py  # ext2 geri yazma: sync/fsync, güç kesintisi benzetimi (SIGKILL), boşaltıcı, birleştirme
python3 -I tests/smp_test.py     # QEMU -smp 2: ikinci çekirdek çalışıyor (nabız sayacı)
```

Hepsini sırayla koşturup özet almak için: `python3 -I tests/run_all.py` (ya da `run_all.py shell_test tcp_test` ile seçerek).
Yol haritası: `docs/roadmap-4.md` (bitenler: `docs/roadmap.md`, `docs/roadmap-2.md`, `docs/roadmap-3.md`).

## Dizin yapısı

| Yol | İçerik |
|---|---|
| `src/` | Kernel (boot, kesmeler, bellek, scheduler, VFS, syscall'lar, Linux uyumluluğu) |
| `user/` | Kullanıcı alanı: `userland` kütüphanesi, Rust programları (`src/bin`), C programları (`c/`), tcc örnekleri (`c-src/`) |
| `tests/` | Uçtan uca testler |
| `tools/` | musl ve tcc derleme betikleri |
| `docs/` | Niyet, yol haritası, kilometre taşı notları |
