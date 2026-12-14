# termios, ANSI/VT100 konsol ve PTY desteği (M33)

Baz commit: `6a868b5`, dal `roadmap-4-i2`.

## Ne yapıldı ve neden

### 36 baytlık Linux x86_64 `Termios` ABI ve TTY giriş kipi (`src/tty.rs`, `src/sysfile.rs`)

`Termios` yapısı Linux x86_64 alan sırasıyla `#[repr(C)]` tanımlandı ve derleme zamanı
`size_of::<Termios>() == 36` kontrolü eklendi. `c_cc` dizisinde `VMIN=6`, `VTIME=5`
indeksleri kullanılıyor. Canonical kip varsayılan; ham kipte tek karakter Enter beklemeden
okunuyor ve `VMIN`/`VTIME` ile okuma süresi sınırlanıyor. Sebep: `busybox stty` ve `vi`,
bu yapıyı `ioctl` ile okuyup yazıyor; alan sırası ya da boyut kayarsa kullanıcı tarafı hata
almadan yanlış değer görür. Bu yüzden boyut, derleyiciye kontrol ettiriliyor.

`O_NONBLOCK = 0o4000` sabiti `src/files.rs` içinde tanımlı ve açılış bayrakları ile
`fcntl(F_GETFL/F_SETFL)` üzerinden taşınıyor. Boş ve bloklamayan TTY/PTY okuması `EAGAIN`
dönüyor; bloklayan kipte okuma, veri gelene kadar bekliyor.

### PTY master/slave ve `/dev/tty` (`src/devfs.rs`, `src/vfs.rs`, `src/sysfile.rs`)

`open` ve `openat` artık tek bir `open_path` yolundan geçiyor. `src/vfs.rs` içindeki
`Filesystem::open_handle` kancası, `src/devfs.rs` tarafında `/dev/ptmx`, `/dev/pts/N` ve
`/dev/tty` için açılışa özel handle üretiyor. Yani aynı dosya düğümü her açılışta yeni bir
PTY çifti verebiliyor. Sebep: `vi` gibi tam ekran programlar bir terminal aygıtı ister;
master tarafı yazdığını slave tarafından okutup ters yönü de çalıştırmak gerekir. PTY kodu
ayrı bir modül yerine `src/devfs.rs` içinde tutuldu, bunun bedeli ileride dosya büyümesi.

Sinyal tarafında `src/scheduler.rs` `SIGHUP=1`, `SIGQUIT=3`, `SIGWINCH=28` sabitlerini dışa
açıyor. `SIGWINCH` varsayılan olarak yok sayılıyor, `SIGHUP` ve `SIGQUIT` yok sayılmıyor;
bu Linux'un kendi varsayılan davranışı. `getpgid` için `src/linux.rs` ve `src/scheduler.rs`
tarafına destek eklendi.

### ANSI/VT100 framebuffer konsolu (`src/fbcon.rs`)

Konsol 16 renkli ANSI/VT100 kaçış dizilerini işliyor: renk, imleç konumu ve imleç
görünürlüğü. Karakterler hücre tamponunda tutuluyor, imleç görünür biçimde yeniden
çiziliyor. Terminal ölçüleri `AtomicU16` ile saklanıyor ve `dimensions()` framebuffer
kilidini almadan okuyor. Sebep: ölçü sorgusu çizim kilidini beklerse, TTY/PTY kilidi
altında çağrılan bir yol kilitleme sırası bozup kilitlenme üretebilir. TTY/PTY kilidi
altında sinyal ya da poll bildirimi yapılmaması da bu yüzden gözetildi.

### BusyBox `vi` ve `stty` etkinleştirildi (`tools/build-busybox.sh`)

`APPLETS` listesine `VI`, `FEATURE_VI_COLON`, `FEATURE_VI_USE_SIGNALS`,
`FEATURE_VI_WIN_RESIZE`, `FEATURE_VI_8BIT` ve `STTY` eklendi. Sebep: `allnoconfig` bu
applet'leri kapalı başlatıyordu; `vi` olmadan PTY ve termios kodunun gerçek bir kullanıcı
programıyla sınanması mümkün değildi. `stty -a` çıktısı da termios ioctl yolunun kanıtı.

### Zamanlama gerilemesi ve düzeltmesi (`src/fbcon.rs`)

İlk I2 tam testinde `poll_test` ve `dhcp_renew_test` zamanlama sınırında kaldı. Değişiklik
öncesi `HEAD` (`6a868b5`) kaynak ağacı ayrı bir kopyada çalıştırıldığında aynı testler
geçti; `QEMU_EXTRA='-vga none'` denemesinde DHCP testi geçti. Bu iki karşılaştırma
framebuffer çizim yolunu işaret etti.

Kök neden kaynakta görüldü: `serial::_print` her çıktı parçasını framebuffer'a da yolluyor,
yeni `fbcon::newline()` ise her satır sonunda tüm hücreleri ve pikselleri yeniden çiziyordu.
İlk düzeltme tam ekran çizimini yalnızca satır kaydırmaya indirdi; DHCP T1 ölçümü yaklaşık
`15,5` saniyeden `9,55` saniyeye düştü, ama `7` saniyelik üst sınır yine aşıldı. İkinci
düzeltme kaydırmada framebuffer satırlarını bellekte taşıyıp (`core::ptr::copy`) yalnızca
yeni alt satırı çiziyor. Sonrasında standart VGA ayarında test geçti. DHCP ve poll protokol
kodlarına dokunulmadı; ortak çizim yükü azalınca iki test de geçti, poll tarafında ayrı bir
ağ mantığı hatası bulunmadı.

## Değişen ve eklenen dosyalar

On bir izlenen dosya değişti, iki dosya eklendi. `git diff --stat`: 11 dosyada `1.665`
ekleme, `301` silme. Yeni dosyalar bu istatistiğe dahil değil.

| Dosya | Değişiklik |
|---|---|
| `src/tty.rs` | `Termios` yapısı, canonical/raw kip, `VMIN`/`VTIME` |
| `src/devfs.rs` | `/dev/ptmx`, `/dev/pts/N`, `/dev/tty` düğümleri ve açılışa özel PTY handle'ları |
| `src/fbcon.rs` | 16 renk ANSI/VT100, hücre tamponu, imleç, kilitlenmesiz `dimensions()` |
| `src/sysfile.rs` | `open` ve `openat` için ortak `open_path`, bayrak aktarımı |
| `src/vfs.rs` | `Filesystem::open_handle` kancası |
| `src/files.rs` | `O_NONBLOCK` sabiti, konsol ve PTY okuma yolu |
| `src/linux.rs` | TTY `ioctl`, `fcntl` bayrakları ve `getpgid` |
| `src/syscall.rs` | `open`/`openat` ve ilgili sistem çağrısı bağlantıları |
| `src/scheduler.rs` | `SIGHUP`/`SIGQUIT`/`SIGWINCH` ve `getpgid` desteği |
| `tests/run_all.py` | `tty_test` tam test sırasına eklendi |
| `tools/build-busybox.sh` | `VI` ve `STTY` applet'leri etkin |
| `tests/tty_test.py` (yeni) | TTY/PTY kabul testi |
| `user/c/ttydemo.c` (yeni) | Termios, PTY ve `vi` senaryolarının kullanıcı tarafı programı |

## Negatif test ve doğrulama

### Negatif deney

PTY slave kilit denetimi geçici olarak devre dışı bırakıldığında `c-ttydemo vi` beklenen
`vi failure stage=13` sonucunu verdi. Denetim geri yüklendikten sonra TTY kabul testi
başarılı oldu. Yani kilit, sessizce yok sayılan bir süs değil; kaldırılınca hata görünür
hale geliyor. Bu denemeden ayrı bir günlük dosyası saklanmadı, rapor yalnızca doğrulama
sırasında kaydedilen hata işaretçisini aktarıyor.

### `tty_test.py`

Komut: `python3 -I tests/tty_test.py`. `cargo build --quiet`, `user` dizininde
`cargo build --release --quiet` ve bu test aynı doğrulama komutunda koştu, çıkış kodu `0`.

```text
QEMU basliyor (derleme + acilis testleri bir iki dakika surebilir)...
[ok]   'c-ttydemo'
[ok]   'busybox stty -a'
[ok]   "busybox printf '\\033[31mANSI\\033[0m\\033[2;3Hcursor\\033[?25l\\033[?25h\\n'"
[ok]   ham kip tek karakteri Enter beklemeden okudu
[ok]   ': > /tmp/vi-test'
[ok]   'c-ttydemo vi'
[ok]   'cat /tmp/vi-test'
[ok]   'echo kabuk-saglam'
[ok]   exit sonrasi sistem kapandi (QEMU cikis kodu 1, beklenen 1)

SONUC: hepsi gecti
```

Test; termios demosunu, `stty -a` çıktısını, ANSI renk ve imleç dizilerini, ham kipte tek
karakter okumayı, PTY üzerinden `busybox vi` ile `/tmp/vi-test` dosyasını yazıp geri
okumayı ve `vi` sonrası kabuğun sağlam kaldığını kapsıyor. `busybox_test` de geçti.

### Tam takım

Komut: `python3 -I tests/run_all.py`. Testler sırayla koştu; `25/25`, süreç çıkış kodu `0`.
Süreler test aracının yuvarlanmış çıktısı.

| Test | Süre (sn) | Çıkış kodu |
|---|---:|---:|
| `shell_test` | 10 | 0 |
| `script_test` | 10 | 0 |
| `tcc_test` | 8 | 0 |
| `disk_test` | 16 | 0 |
| `signal_test` | 14 | 0 |
| `jobs_test` | 13 | 0 |
| `net_test` | 9 | 0 |
| `tcp_test` | 180 | 0 |
| `loopback_test` | 30 | 0 |
| `poll_test` | 12 | 0 |
| `dhcp_test` | 17 | 0 |
| `dhcp_renew_test` | 23 | 0 |
| `sigh_test` | 14 | 0 |
| `jobctl_test` | 23 | 0 |
| `tools_test` | 12 | 0 |
| `cache_test` | 10 | 0 |
| `stack_test` | 7 | 0 |
| `mmap_test` | 7 | 0 |
| `kstack_test` | 7 | 0 |
| `irq_test` | 17 | 0 |
| `smp_test` | 8 | 0 |
| `tty_test` | 8 | 0 |
| `busybox_test` | 10 | 0 |
| `diskirq_test` | 16 | 0 |
| `writeback_test` | 60 | 0 |

M32 paketinde `24` test vardı; `tty_test` bu turda eklendi ve toplam `25` oldu. Testlerin
ayrı kayıtları `/tmp/rustos-tests` altında.

### SMP 4 `race-probe`

Komut: `RACE_SMP=4 RACE_KVM=1 RACE_FEATURES=race-probe RACE_ROUNDS=150 python3 -I tests/smp_race_test.py 2`

```text
tur=1 sonuc=bitti sure=0.0s schedstress bitti hata=0
tur=2 sonuc=bitti sure=0.0s schedstress bitti hata=0
[ok]   yaris yakalanmadi
[ok]   exit sonrasi sistem kapandi (QEMU cikis kodu 1, beklenen 1)

SONUC: hepsi gecti
```

2/2 temiz: iki tur da `0.0s`, `hata=0`, yarış yakalanmadı, panik yok.

### Son kontroller

- `git diff --check`: hata vermedi.
- I2 kabul testi, `25` testlik tam paket ve iki turluk SMP yarış testi geçti.

## Sınırlar ve açık kalanlar

- PTY kodu ayrı bir `src/pty.rs` modülünde değil, `src/devfs.rs` içinde duruyor. Davranış
  doğru, ama dosya büyüdükçe bakımı zorlaşacak; ayrı modül I3 sırasında düşünülebilir.
- Negatif deneyden ayrı bir günlük dosyası kalmadı; `vi failure stage=13` sonucu rapordaki
  hata işaretçisinden aktarıldı, bağımsız bir kayıtla yeniden üretilmedi.
- Zamanlama düzeltmesindeki `15,5` ve `9,55` saniye değerleri hata ayıklama sırasında alınan
  tek ölçümler; kayıtlı bir ölçüm serisi değil. `7` saniyelik üst sınır testin kendi
  eşiği, ayrı bir ölçüm değil.
- Sıradaki adım `I3`: `/proc` dosya sistemi, `AF_UNIX` soketleri ve `epoll`
  (`busybox ps` desteği dahil).
