# Yol haritası 2 ve devir notu

Bu dosya iki iş görür: (1) şu ana kadar ne yapıldığının özeti, (2) bundan sonraki yol. Yeni bir oturum açan biri (ya da
Claude) önce burayı, sonra `README.md`'yi ve gerekirse `docs/notes/` altındaki ilgili notu okuyarak devam edebilir.
Son güncelleme: 2026-11-05. Bölüm 5'teki A-F maddelerinin hepsi bitti (TCP, DHCP/DNS, sinyaller, araçlar, depolama,
sağlamlaştırma/SMP başlangıcı); her biri ayrı commit'te, notu `docs/notes/m15`-`m20` altında. Sıradaki iş için bölüm 5 sonuna bakın.

## 0. Hızlı bakış

- Proje: Rust ile sıfırdan yazılmış, Unix benzeri, x86_64 öğrenme işletim sistemi. QEMU/UEFI üzerinde Limine ile açılır.
  Amaç ürün değil, bir OS'un nasıl çalıştığını yazarak öğrenmek. Kullanıcı Mami (`muhammetarbag`), Türkçe konuşulur.
- Konum: `~/Work/Yazilim/Projeler/rust-os`. Çalışma bir git worktree'sinde yürüdü:
  `~/Work/Yazilim/Projeler/rust-os/.claude/worktrees/m0-boot`, dal `worktree-m0-boot`. `main` yalnızca ilk iskelet
  commit'ini (`58ec22c`) içerir; bu dal `main`'e MERGE EDİLMEDİ ve remote yok (push yapılmadı). Merge kararı kullanıcıya ait:
  `cd ~/Work/Yazilim/Projeler/rust-os && git merge worktree-m0-boot` (hızlı ileri alma olur).
- Boyut: kernel `src/` yaklaşık 7300 satır Rust; kullanıcı alanı (`user/`) Rust + C.
- Çalıştırma: `./tools/build-musl.sh && ./tools/build-tcc.sh` (bir kez; indirir ve derler, çıktılar `third_party/` altında,
  git'e girmez), sonra `./run.sh`. Kabuk seri terminalde ve ekrandaki yazı konsolunda; `exit` ile QEMU kapanır.
- Testler (hepsi şu an geçiyor, her biri 1-3 dakika sürer, sırayla çalıştırılmalı: `disk_test` diski siler):
  `python3 -I tests/shell_test.py` (23 adım), `tcc_test.py` (13), `disk_test.py`, `signal_test.py` (8), `jobs_test.py` (20),
  `net_test.py` (12), `tcp_test.py` (TCP), `dhcp_test.py` (DHCP + DNS), `sigh_test.py` (sinyal işleyicileri), `jobctl_test.py` (iş denetimi), `tools_test.py` (araçlar + ed; diski sıfırlar, ana makinede e2fsck), `cache_test.py` (ext2 blok önbelleği), `stack_test.py` (kullanıcı yığını büyümesi), `kstack_test.py` (çekirdek yığını koruma sayfası; taşmada QEMU'yu kendisi öldürür), `irq_test.py` (ağ kesmesi), `smp_test.py` (`-smp 2`). Ayrıca kernel her açılışta kendi testlerini çalıştırır (bellek, scheduler, kullanıcı alanı,
  dosya sistemi, `cowtest`, `sigtest`, musl C programları); biri düşerse panic eder ve kabuk hiç açılmaz.

## 1. Şu ana kadar yapılanlar

Kilometre taşları (ayrıntı için `docs/roadmap.md` ve `docs/notes/`; her notta "ne yapıldı, neden, nasıl doğrulandı, sınırlar" var):

| Adım | Ne | Not dosyası |
|---|---|---|
| M0 | Limine ile QEMU'da boot eden minimal kernel | (roadmap.md) |
| M1 | Seri port sürücüsü, spinlock, `println!` | `m1-seri-port.md` |
| M2 | GDT/TSS/IDT, istisnalar, PIC, PIT, klavye kesmesi | `m2-kesmeler.md` |
| M3 | Fiziksel çerçeve ayırıcı (bit eşlem), 4 seviyeli sayfa tabloları, kernel heap | `m3-bellek.md` |
| M4 | Çekirdek thread'leri, bağlam değişimi, öncelikli (preemptive) round-robin scheduler | `m4-gorevler.md` |
| M5 | Ring 3, `syscall/sysret`, ELF yükleyici, süreç başına adres alanı, `fork`/`exec`/`wait` | `m5-kullanici-alani.md` |
| M6 | VFS, tar kök dosya sistemi, RAM `/tmp`, fd tablosu, dosya syscall'ları; sonra virtio-blk + ext2 (`/data`, kalıcı) | `m6-dosya-sistemi.md`, `m6b-disk.md` |
| M7 | TTY (satır düzenleme, echo), klavye, borular, çalışma dizini, `execve` argv, kabuk (`sh`) ve temel komutlar | `m7-terminal.md` |
| M8 | Linux syscall uyumluluğu (`brk`, `mmap`, `writev`...), SSE/FPU durumu, musl ile derlenmiş statik C programları | `m8-libc.md` |
| M9 | OS içinde `tcc` ile C derleme | `m9-derleyici.md` |

M0-M9 sonrası eklenenler (hepsi bitti, testli, commit'li):

| Özellik | Commit | Not |
|---|---|---|
| Ekran (framebuffer) konsolu, `tools/screenshot.py` | `0917c4a` | `m10-ekran.md` |
| Süreç grupları, sinyaller, Ctrl-C | `be7beb4` | `m11-sinyaller.md` |
| Arka plan işleri (`&`, `jobs`, `fg`), `wait4` WNOHANG, `/dev/null`, `/dev/zero` | `17dc445` | `m12-arka-plan-isleri.md` |
| Copy-on-write `fork` (çerçeve paylaşım sayacı, COW sayfa hatası) | `33289b6` | `m13-copy-on-write.md` |
| Ağ: virtio-net, ARP, IPv4, ICMP, UDP soketleri (`ifconfig`, `ping`, `udpecho`, `udpsend`) | `973387d` | `m14-ag.md` |
| TCP: durum makinesi, soketler, `nc`, `wget`, `httpd`, `sum`, `netdrop` | `2b2df45` | `m15-tcp.md` |
| DHCP istemcisi, DNS çözümleyici, `nslookup`, adla `wget`/`nc`/`ping` | `a25fe96` | `m16-dhcp-dns.md` |
| Kullanıcı sinyal işleyicileri, `alarm`/`setitimer`, SIGSEGV, SIGPIPE/SIGCHLD, Ctrl-Z, `bg`/`fg` | `8afbb52` | `m17-sinyal-isleyicileri.md` |
| RTC saati, zaman damgaları, `rename`/`ftruncate`/`utimensat`, `cp mv sort ... ed` | `e1c4654` | `m18-dosya-araclari.md` |
| Ortak virtqueue modülü, ext2 blok önbelleği, `diskstat` | `3ca226a` | `m19-depolama-cilasi.md` |
| Kullanıcı yığını büyümesi, çekirdek yığını koruma sayfaları | `40915b4` | `m20-saglamlastirma.md` (F1, F2) |
| Ağ kesmesi (virtio-net alım IRQ'su), µs saati (TSC), `netirq` | `3620b52` | `m20-saglamlastirma.md` (F3) |
| SMP başlangıcı: ikinci çekirdek çalışıyor (`cpuinfo`) | (bkz. git log) | `m20-saglamlastirma.md` (F4) |

Şu an OS'un yapabildikleri: kabukta boru/yönlendirme/arka plan işleri/Ctrl-C; Rust ve (musl ile derlenmiş) C programları;
OS içinde `tcc` ile C derleyip çalıştırma; `/data` altında kalıcı ext2 disk; ekranda ve seri portta konsol; ağ geçidine
`ping`, ana makine ile UDP gidiş-dönüş.

## 2. Mimari özeti (kodu nerede bulursun)

- Açılış/donanım: `boot.rs` (Limine istekleri: HHDM, bellek haritası, framebuffer, `initrd.tar` modülü), `gdt.rs`, `idt.rs`
  (ISR assembly stub'ları + `interrupt_handler`), `pic.rs`, `pit.rs` (100 Hz), `serial.rs`, `keyboard.rs`, `fbcon.rs`, `fpu.rs`, `pci.rs`.
- Bellek: `pmm.rs` (bit eşlem + çerçeve başına paylaşım sayacı), `vmm.rs` (`AddressSpace`: süreç başına PML4, COW), `heap.rs`
  (bağlı liste ayırıcı, 24 MiB), `elf.rs`.
- Süreçler: `scheduler.rs` (görevler, sinyaller, süreç grupları, bekleme), `process.rs` (`spawn`/`fork`/`exec`/`wait4`,
  kullanıcı belleğine güvenli erişim), `syscall.rs` (giriş asm'si + ana tablo), `linux.rs` (Linux uyumluluk çağrıları),
  `waitqueue.rs`, `sync.rs` (kesme kapatan spinlock).
- Dosya sistemi: `vfs.rs` (bağlama tablosu; `/`=tar, `/tmp`=RAM, `/dev`, `/data`=ext2), `tarfs.rs`/`initrd.rs`, `ramfs.rs`,
  `devfs.rs`, `ext2.rs`, `blockdev.rs` (virtio-blk), `files.rs` (fd tablosu, `Handle` arayüzü), `sysfile.rs`, `pipe.rs`, `tty.rs`.
- Ağ: `virtio_net.rs`, `net.rs` (yığın + UDP soketleri + `netd` iş parçacığı), `sysnet.rs`.
- Kullanıcı alanı: `user/` ayrı bir Cargo projesi (`userland` kütüphanesi: syscall sarmalayıcıları, `entry!` makrosu,
  `println!`; programlar `user/src/bin/*.rs`); C programları `user/c/*.c` (host'ta musl ile derlenir, `/bin/c-<ad>` olur);
  tcc örnek kaynakları `user/c-src/*.c`. `run.sh` hepsini derleyip `target/rootfs` → `initrd.tar` yapar.
- Test altyapısı: `tests/harness.py` (QEMU'yu `./run.sh` ile başlatıp kabuğu seri porttan sürer), her test bir betik.

## 3. Önemli kararlar ve tuzaklar (yeni oturum için)

- Toolchain: Rust stable 1.99, hedef `x86_64-unknown-none`, `-C relocation-model=static` (Limine PIE'yi reddeder).
  `limine` crate'inin 0.6.5 sürümü nightly istiyor, bu yüzden `limine = "=0.5.0"` kullanılıyor.
- Sistem çağrıları Linux x86_64 numaralarını kullanır (musl'u olduğu gibi çalıştırmak için). Bu OS'a özgü olanlar 400+:
  `readdir` 400, `sleep` 401 (vuruş cinsinden), `tcsetpgrp` 402, `meminfo` 403, `ping` 404, `netinfo` 405.
- Yolların hepsi çalışma dizinine göre çözülür (`scheduler::absolute_path`); yalnızca mutlak yol çözümleme VFS'tedir.
- Kilit disiplini: `SpinLock` kilit tutulurken kesmeleri kapatır. Kilit tutarken UYUMAYIN (`scheduler::sleep`, ARP çözümü gibi)
  ve scheduler kilidi altında `Handle` düşürmeyin (boru uçlarının `Drop`'u başka görevleri uyandırabilir). Kernel nesnelerinin
  kilit sırası: SCHEDULER → PMM/HEAP; SERIAL → FBCON; `tty` içinde scheduler çağrısı kilit dışında yapılır.
- Bekleyen çağrılar `WaitQueue::wait_until` kullanır ve sinyalle erken dönebilir (`false` döner); bunu `EINTR`'a çevirin.
- Test yazarken: Boru/UDP mesaj sınırı korumaz (bir `read` tüm `write`'ları getirmeyebilir); testlerde dosya sonuna kadar okuyun.
  Gerçekten hata yakalayabildiğini göstermek için testi bilerek bozup düştüğünü görmek bu projede alışkanlık oldu.
- Bu oturumun worktree korumasının (guard) kısıtı: Karmaşık kabuk komutları (heredoc, değişkenli döngü/`for t in`, boruyla `run.sh`'a
  girdi vermek, `python -c` ile çok satırlı betik) "git işlemi olmadığı doğrulanamıyor" diye reddedildi. Komutları sade tutun,
  dosyaları Write/Edit araçlarıyla yazın, Python betiklerini dosya olarak çalıştırın.
- Davranış kuralları (kullanıcı verdi): Sormadan ilerle, her kilometre taşında worktree dalına commit at. YİNE DE sor:
  `main`'e merge, push/force-push, sistem paketi kurulumu, gizli bilgi, geri dönüşsüz silme. İndirilen kaynaklar (musl 1.2.5, tcc)
  `tools/*.sh` ile geçici dizinde derlenir; sağlama toplamları güvenilir bir referansla doğrulanmadı.
- `target/disk.img` (ext2) yeniden başlatmalar arasında korunur; `disk_test.py` onu siler. Sıfırlamak için dosyayı silmek yeter.
- Ağ testi için QEMU `-netdev user` kullanılır; `QEMU_NETDEV_EXTRA` ortam değişkeniyle `hostfwd=...` eklenir.

## 4. Bilinen eksikler (özet; ayrıntılar ilgili notlarda)

DHCP'de kira yenileme, DNS'te TCP/önbellek/CNAME yok; TCP'de tıkanıklık denetimi/SACK/loopback yok (m15-tcp.md); sigaltstack/sigsuspend/gerçek zamanlı sinyal kuyruğu yok (m17); ext2'de günlük yok, yalnızca okuma için yazma-geçişli blok önbelleği var (m19); `mprotect` ile COW sayfası salt okunur yapılırsa koruma delinir; gerçek donanım desteği yok;
SMP yalnızca "ikinci çekirdek çalışıyor" gösterisi (scheduler/kilitler tek çekirdeklik varsayar, m20 F4); disk ve ağ gönderimi kesme yerine yoklama
kullanıyor (ağ alımı kesmeli, m20 F3); kernel yığını sabit 64 KiB; ekran konsolunda imleç ve renk yok.
AÇIK SORUN: 16 testlik son regresyonda bir kez, `disk_test`in ikinci açılışında kernel'in kendi `cowtest` adımında sistem donmuştu; 17+ yeniden açılışta tekrarlanmadı
(ayrıntı ve yakalama yöntemi: `docs/notes/m20-saglamlastirma.md`, "Regresyon ve bilinen aralıklı sorun"). Yeni iş başlamadan önce araştırılmalı.

## 5. Yol (sırayla ilerlenir)

Çalışma biçimi: Sırayla ilerlenir. Her madde bitince testleri çalıştırılır, not yazılır (`docs/notes/`), README/hafıza güncellenir,
commit atılır, sonraki maddeye geçilir. Her maddenin "bitti ölçütü", otomatik bir testle (gerçek karşı tarafla ya da kernel açılış
testiyle) gösterilebilir olmak zorunda. Tahminler kabadır; sıra ve kapsam gerçeğe göre güncellenir.

### A. TCP ve ilk ağ uygulamaları  <- BİTTİ (2026-11-04; `docs/notes/m15-tcp.md`, `tests/tcp_test.py`)
Sonuç: tasarım taslağı büyük ölçüde uygulandı; sapmalar: TIME_WAIT atlanmadı (1 sn), 3 yinelenen ACK'te hızlı yeniden gönderim eklendi,
test için `netdrop` (syscall 406) ve `sum -y` eklendi. Aşağıdaki taslak tarihsel kayıt olarak duruyor.
- TCP durum makinesi (3'lü el sıkışma, veri, ACK, yeniden gönderim, FIN ile kapanış, RST), pencere/MSS.
- Linux numaralı `SOCK_STREAM` soketleri: `socket` (type 1), `connect` 42, `accept` 43/`accept4` 288, `listen` 50, `shutdown` 48,
  `read`/`write`/`close` ve `sendto`/`recvfrom` (bağlı soketlerde `write`/`read`'e eşlenir).
- Programlar: `nc` (istemci), `wget` (HTTP/1.0 GET), `httpd` (dosya sunan basit HTTP sunucusu), test için bayt toplamı yazan `sum`.
- Bitti ölçütü: Guest'ten ana makinedeki bir HTTP sunucusuna 100 KB'lık rastgele dosya indirilir (bayt toplamı ve uzunluk doğru);
  ana makineden guest'teki `httpd`'ye (port yönlendirmeyle) istek atılıp tcc ikilisi (400+ KB) indirilir ve orijinalle karşılaştırılır;
  kapalı porta bağlanma `ECONNREFUSED` verir.
- Tasarım taslağı (kodlamaya hazır):
  - Yeni `src/tcp.rs`; `net.rs`'te `PROTOCOL_TCP = 6` → `tcp::handle_segment`, `netd` her vuruşta `tcp::tick()` çağırır;
    `net::send_ip` ve `checksum` `pub(crate)` yapılır. TCP sağlama toplamı sahte başlıkla (src, dst, 0, 6, uzunluk) hesaplanır.
  - Tablolar: `CONNS: Vec<Arc<Conn>>`, `LISTENERS`. `Conn { yerel port, uzak ip/port, SpinLock<Tcb>, WaitQueue, dinleyici }`.
    `Tcb`: durum (SynSent, SynReceived, Established, FinWait1, FinWait2, CloseWait, Closing, LastAck, Closed), `iss, snd_una, snd_nxt,
    snd_wnd, rcv_nxt`, `send_buf` (snd_una'dan itibaren, uçuştakiler dahil), `recv_buf`, `fin_queued/fin_sent/fin_received`,
    `ack_pending`, RTO ve yeniden deneme sayacı, hata, `app_closed` + `linger` süresi. Sıra sayıları `wrapping` aritmetikle karşılaştırılır.
  - Kural: Segmentler kilit altında üretilir (`build_output`), kilit BIRAKILDIKTAN sonra `send_ip` ile gönderilir (ARP çözümü uyuyabilir).
    Gönderim tek yerden: `Tcb::build_output` (SYN/SYN-ACK, veri parçaları MSS=1460 ve pencere sınırıyla, FIN, saf ACK).
  - Yeniden gönderim: `tick()` süresi dolan bağlantıda `snd_nxt = snd_una` (go-back-N), `fin_sent=false`, RTO ikiye katlanır (1 sn'den 8 sn'ye),
    6 denemeden sonra `ETIMEDOUT`. Sırasız gelen veri atılır ve ACK'lenir (karşı taraf yeniden gönderir). TIME_WAIT atlanır (hemen Closed);
    uygulama kapatınca kalan bağlantı `linger` süresiyle zorla kapatılır.
  - Soket nesnesi `TcpSocket` (`Handle`): `Fresh → Bound(port) → Listening(Listener) | Connected(Conn)`. `Handle`'a `connect`, `listen`, `accept`,
    `shutdown_write` varsayılanlarıyla (ENOTSOCK) eklenir. `Drop` ağ gönderimi yapmaz (çıkış yolunda kesmeler kapalı olabilir), yalnızca bayrakları
    kurar; FIN'i `tick()` gönderir. Bilinmeyen bağlantıya gelen segmente RST yanıtı verilir (kapalı port `ECONNREFUSED`).
  - Testler: `tests/tcp_test.py` — ana makinede Python HTTP sunucusu/istemcisi, `hostfwd=tcp:127.0.0.1:PORT-:8080`; rastgele 100 KB için
    guest'te `sum` ile bayt toplamı karşılaştırılır.

### B. DHCP ve DNS  <- BİTTİ (2026-11-05; `docs/notes/m16-dhcp-dns.md`, `tests/dhcp_test.py`)
- DHCP istemcisi (adres, ağ geçidi, DNS sunucusu açılışta öğrenilir; sabit adres yedek olarak kalır).
- DNS çözümleyici (UDP, A kaydı) ve `nslookup`; `wget`/`nc` ad kabul eder.
- Bitti ölçütü: Adres DHCP'den gelir (QEMU kullanıcı modu ağı yanıtlar); `nslookup` ana makinenin çözebildiği bir adı
  (ör. `localhost`) çözer; `wget` bir adla indirir.

### C. Kullanıcı sinyal işleyicileri ve iş kontrolü  <- BİTTİ (2026-11-05; `docs/notes/m17-sinyal-isleyicileri.md`, `tests/sigh_test.py`, `tests/jobctl_test.py`)
- `rt_sigaction`, `rt_sigprocmask`, `rt_sigreturn`: kullanıcı yığınına sinyal çerçevesi kurma, işleyiciyi çağırma, geri dönme.
- `SIGSEGV` yakalama, `SIGCHLD`, `SIGALRM` (`alarm`), `SIGPIPE`; `SIGSTOP`/`SIGCONT`, Ctrl-Z, kabukta `bg`.
- Bitti ölçütü: C programı `signal(SIGINT, işleyici)` ile Ctrl-C'yi yakalar ve devam eder; `alarm` ile zamanlayıcı sinyali
  gelir; `SIGSEGV` işleyicisi çağrılır; kabukta Ctrl-Z ile durdurulan iş `bg`/`fg` ile devam eder.

### D. Kullanıcı alanı araçları  <- BİTTİ (2026-11-05; `docs/notes/m18-dosya-araclari.md`, `tests/tools_test.py`)
- Çekirdek: `rename`, `ftruncate`, `utimensat` (zaman damgaları), `fsync`.
- Araçlar: `cp`, `mv`, `head`, `tail`, `ls -l`, `touch`, `sort`, `uniq`, `tee`, `more`, küçük bir metin düzenleyici (`ed` tarzı ya da satır düzenleyici).
- Bitti ölçütü: OS içinde bir C dosyası düzenleyici ile yazılır, `tcc` ile derlenir, çalıştırılır; araçlar kendi testlerini geçer.

### E. Depolama cilası  <- BİTTİ (2026-11-05; `docs/notes/m19-depolama-cilasi.md`, `tests/cache_test.py`)
- Sanal kuyruk kodunu (disk + ağ) ortak modüle çıkarma.
- ext2 için blok önbelleği (okuma); `rename`/`ftruncate`/zaman damgaları D'de yapıldı.
- Bitti ölçütü: Aynı iş yükü önbellekle belirgin biçimde az disk isteği yapar (sayaçla gösterilir); disk testi ve `e2fsck` temiz.

### F. Sağlamlaştırma (sırası boşluklara göre)  <- BİTTİ (2026-11-05; `docs/notes/m20-saglamlastirma.md`; testler: `stack_test`, `kstack_test`, `irq_test`, `smp_test`)
- Kernel yığınlarına koruma sayfası, taşma tespiti; kullanıcı yığını büyümesi (isteğe bağlı sayfa).
- Kesme tabanlı aygıt G/Ç (en az ağ için) ve ağ gecikmesini düşürme.
- Fırsat olursa: SMP (ikinci çekirdeği uyandırma) başlangıcı.
- Bitti ölçütü: Her biri ayrı bir testle gösterilir; SMP yalnızca ikinci çekirdeğin çalıştığını göstermekle sınırlı.
- Sonuç: F1 kullanıcı yığını büyümesi, F2 çekirdek yığını koruma sayfaları, F3 ağ alım kesmesi (+ µs saati), F4 ikinci çekirdek;
  ayrıntı ve sınırlar `docs/notes/m20-saglamlastirma.md`.

### G. Olası sonraki işler (henüz planlanmadı; ihtiyaca göre seçilir)
- Gerçek SMP (m20 F4'ün sınırları): CPU başına GDT/TSS/IDT, yerel APIC zamanlayıcı, çalışma kuyruğu, çok çekirdek güvenli kilitler, TLB shootdown.
- Disk için kesme/DMA tamamlanma bildirimi, ağ gönderiminde kesme; `poll`/`select` (şimdilik `nc` gibi araçlar iki süreç kullanıyor).
- TCP: tıkanıklık denetimi, SACK, loopback; DNS: önbellek, TCP'ye geçiş; DHCP kira yenileme; `ed` için regex, `sh` için `;`/`&&`/değişken.
- `main` dalına merge ve uzak depo (remote) kararı kullanıcıya ait.

## 6. Yeni oturumda nasıl devam edilir

1. `cd ~/Work/Yazilim/Projeler/rust-os/.claude/worktrees/m0-boot && git status && git log --oneline | head` (temiz bekleniyor; en üstte F4 (SMP) commit'i).
2. Bu dosyayı ve `README.md`'yi oku; hafızadaki kayıt (`project-rust-os`) aynı durumu özetler.
3. İstersen önce hızlı bir sağlık denetimi: `python3 -I tests/shell_test.py` (yaklaşık 2 dakika).
4. Bölüm 5'teki A-F bitti; devam için bölüm 5.G'deki adaylardan birini seç (ya da kullanıcıya sor). Her maddede yöntem aynı: önce okuma,
   küçük adımlar, gerçek karşı tarafla test, testi bilerek bozup düştüğünü görme, not, commit.
