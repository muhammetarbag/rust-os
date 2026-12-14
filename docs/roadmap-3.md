# Yol haritası 3

`docs/roadmap.md` (M0-M9) ve `docs/roadmap-2.md` (A-F) tamamen bitti. H0-H6 ve M29-M30 tamamlandı; sıradaki yol için `docs/roadmap-4.md` dosyasına bakın. Bu dosya tarihsel yolu tutar. Sıra Claude'un önerisidir
(kullanıcı "bir süre senin önerilerinle gidelim" dedi, 2026-11-05); çalışma biçimi roadmap-2 bölüm 5 başındakiyle aynı:
küçük adımlar, gerçek karşı tarafla test, testi bilerek bozup düştüğünü görme, `docs/notes/` altına not, README/roadmap/hafıza
güncelleme, commit. `main`'e merge, push ve sistem paketi kurulumu hâlâ kullanıcıya sorulur.

Devir için önce `docs/roadmap-2.md` bölüm 0-4 (mimari, tuzaklar) okunur; bu dosya yalnızca "sırada ne var" sorusunu yanıtlar.

## Sıra ve gerekçe

| # | Madde | Neden bu sırada |
|---|---|---|
| H0 | Test koşucusu (`tests/run_all.py`) | Artık 16 test var; her maddeden sonra regresyon tek komut olmalı. Yarım saatlik iş. |
| H1 | `poll`/`select` | Gerçek programların neredeyse hepsi ister; `nc` gibi araçlar şimdi iki süreçle hile yapıyor. Sonraki maddelerin (busybox, sunucular) önkoşulu. |
| H2 | Kabuk betikleri | `;` `&&` `||`, değişkenler, glob, `sh dosya`. Günlük kullanımda en çok hissedilen eksik; testleri de betikle yazılabilir kılar. |
| H3 | busybox uyumluluğu | Gerçek, büyük bir statik ikilinin çalışması çekirdeğin Linux uyumluluğunun en sert testi; eksik syscall listesini kendisi çıkarır. M8'de ertelenmişti. |
| H4 | Ağ cilası | TCP Reno tıkanıklık denetimi, loopback (127.0.0.1), DHCP kira yenileme, DNS önbellek + CNAME. |
| H5 | Disk kesmesi ve gerçek `fsync` | Disk yoklama yerine kesmeyle; yazma önbelleği + `fsync` anlam kazanır. |
| H6 | Gerçek SMP | En öğretici ama en pahalı; kilit disiplininin tamamını yeniden gözden geçirir. Hepsinin sonuna, diğerleri oturduktan sonra. |

Sıra değişebilir: bir madde beklenenden pahalı çıkarsa burada not düşülür.

## H0. Test koşucusu  <- BİTTİ (2026-11-05)
- `tests/run_all.py`: tüm testleri sırayla koşturur, özet basar, düşen sayısını çıkış koduyla döner.

## H1. poll / select  <- BİTTİ (2026-11-05; `docs/notes/m21-poll-select.md`, `tests/poll_test.py`)
- Linux numaraları: `poll` 7, `ppoll` 271, `select` 23, `pselect6` 270 (`epoll` bu madde dışında).
- `Handle`'a hazır olma sorgusu (okunabilir / yazılabilir / kapandı / hata) eklenir: boru, TTY, `/dev/null`, UDP ve TCP soketleri,
  normal dosyalar (hep hazır).
- Beklemek için tek bir genel uyandırma kuyruğu: durum değiştiren her yer (boru yazma/kapanma, TTY girdisi, soket olayları)
  onu bildirir; `poll` hazır olanı kontrol eder, yoksa kuyrukta zaman aşımıyla bekler ve yeniden kontrol eder. Basit ve doğru; ince
  taneli kuyruk sonraya.
- Sinyal gelirse `EINTR` (SA_RESTART bu çağrılarda yeniden başlamaz, Linux gibi); zaman aşımı 0 / sonsuz / ms doğru.
- Bitti ölçütü: C programı `select` ile stdin + boru + TCP soketini birlikte bekler; Rust tarafında `poll` kütüphane sarmalayıcısı;
  `nc` tek süreçle çalışır; ana makine tarafı gerçek karşı taraf (TCP). Zaman aşımı, Ctrl-C ve kapanan uç (`POLLHUP`) ayrı adımlarla sınanır.

## H2. Kabuk betikleri  <- BİTTİ (2026-11-05; `docs/notes/m22-kabuk-betikleri.md`, `tests/script_test.py`)
- `;`, `&&`, `||`, `$DEĞİŞKEN`, `$?`, `VAR=değer`, `export`, tek/çift tırnak, `*` ve `?` glob, `#` yorum, `sh dosya` ile betik çalıştırma,
  `#!` satırı (çekirdekte `execve`), `if/then/else/fi`, `for ... in ...; do ...; done`, `while`.
- Bitti ölçütü: OS içinde yazılan betik (`ed` ile) çalışır; koşul, döngü ve glob içeren betik doğru çıktıyı verir; `shell_test` düşmez.

## H3. busybox uyumluluğu  <- BİTTİ (2026-11-05; `docs/notes/m23-busybox.md`, `tests/busybox_test.py`)
- Statik musl ile busybox derle (`tools/build-busybox.sh`, indirme gerektirir; sağlama toplamı güvenilir bir referansla doğrulanamıyorsa
  roadmap-2'deki gibi not düşülür), initrd'ye `/bin/busybox` ve birkaç bağ (`ash`, `ls`, `grep`, `sed`, `awk`, `find`, `xargs`, `tar` ...).
- Eksik syscall'lar bu işin çıktısıdır: çalıştır, düşen syscall'ı ekle, tekrarla.
- Bitti ölçütü: `busybox ash` açılır; en az 15 applet (`sed`, `awk`, `find`, `xargs`, `tar`, `grep`, `sort`, `wc`, `cut`, `tr`, `diff` ...)
  kendi testlerini ana makinedeki çıktıyla karşılaştırarak geçer.

## H4. Ağ cilası  <- BİTTİ (2026-11-05; `docs/notes/m24-ag-cilasi.md`, `tests/loopback_test.py`, `tests/dhcp_renew_test.py`, `tests/dhcp_test.py`)
- TCP Reno (yavaş başlangıç, tıkanıklık sakınma, hızlı kurtarma); `netdrop` ile kayıplı hatta ölçülebilir iyileşme.
- Loopback (`127.0.0.1`): aynı makinede `httpd` + `wget`; ana makineye bağımlılığı olmayan test.
- DHCP kira yenileme; DNS önbellek, CNAME takibi.
- Bitti ölçütü: Her biri sayaç ya da zamanla gösterilir (tıkanıklık penceresi evrimi, loopback transferi, yenileme paketi, önbellek isabeti).

## H5. Disk kesmesi ve gerçek fsync  <- BİTTİ (2026-11-05; `docs/notes/m25-disk-kesmesi-fsync.md`, `tests/diskirq_test.py`, `tests/writeback_test.py`)
- virtio-blk tamamlanma kesmesi (yoklama yerine uyuma); isteğe bağlı: ext2 yazma önbelleği (geri yazma) + `fsync`/`sync`.
- Bitti ölçütü: Disk G/Ç sırasında CPU başka göreve geçer (ölçülür); `fsync` sonrası çökme benzetimi (QEMU'yu sert öldürme) tutarlı;
  `e2fsck` temiz.

## H6. Gerçek SMP  <- BİTTİ (2026-11-05; `docs/notes/m26-smp-gdt-lapic.md`, `docs/notes/m27-smp-bkl-gorevler.md`, `docs/notes/m28-smp-tlb-workqueue.md`, `tests/smp_test.py`)
- H6a (BİTTİ): CPU başına GDT/TSS, `PerCpu` yapısı, `swapgs` disiplini, yerel APIC sürücüsü ve kalibre edilmiş periyodik LAPIC zamanlayıcısı; 23/23 test firesiz.
- H6b (BİTTİ): Büyük Çekirdek Kilidi (BKL - Big Kernel Lock) ve AP'de görev çalıştırma (iki CPU'da eşzamanlı kullanıcı alanı paralel ilerlemesi, `spinwork` testi, 23/23 test firesiz).
- H6c (BİTTİ): IPI tabanlı TLB shootdown (`VECTOR_IPI_TLB = 50`), çekirdek çalışma kuyrukları (`src/workqueue.rs` ve `kworker`), Ring 0 kesmelerinde ve TLB IPI'larında BKL muafiyeti ile kilitlenmelerin önlenmesi; 23/23 test firesiz.

## Kayıt defteri (bitenler)

| Madde | Tarih | Commit | Not |
|---|---|---|---|
| H0 | 2026-11-05 | `3c85608` | `tests/run_all.py` |
| H1 | 2026-11-05 | `2ad914e` | `poll`/`ppoll`/`select`/`pselect6`, tek süreçli `nc`, fd sınırı 256; 17/17 test |
| H5 | 2026-11-05 | "Kesmeyle disk G/C..." ve "Geri yazma onbellegi..." (git log) | virtio-blk kesmesi + uyuyabilen Mutex, hemen yeniden zamanlama, ext2 geri yazma + fsync/sync + boşaltıcı; yazma isteği 24 kat az |
| H4 | 2026-11-05 | "Loopback, TCP Reno..." ve "DHCP kira yenileme, DNS onbellegi" (git log) | loopback, Reno, sıfır pencere düzeltmesi, DHCP yenileme, DNS önbelleği + CNAME; `tcp_test` 360 → 160 sn |
| H3 | 2026-11-05 | "busybox uyumlulugu" (git log) | busybox 1.36.1 (55 applet, ash) çalışıyor; `rt_sigsuspend`, `st_ino`, `chown`, `link` eklendi |
| H2 | 2026-11-05 | "Kabuk betikleri" (git log) | kabuk dili (değişken, `$()`, glob, if/for/while, betik, `#!`), `exec` 96 argüman |
| H6a | 2026-11-05 | `2e5558b` | CPU başına GDT/TSS, swapgs per-CPU yığını, yerel APIC MMIO ve periyodik LAPIC zamanlayıcısı; 23/23 test |
| H6b | 2026-11-05 | `1300912` | Büyük Çekirdek Kilidi (BKL), bağlam değişiminde kilit devri, AP'de görev zamanlama, paralel spinwork (2 CPU); 23/23 test |
| H6c | 2026-11-05 | `90c7c80` | IPI TLB shootdown, çekirdek çalışma kuyrukları (workqueue/kworker), kesmelerde BKL deadlock çözümü; 23/23 test |
