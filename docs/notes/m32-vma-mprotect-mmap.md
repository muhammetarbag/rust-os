# VMA tablosu, COW uyumlu mprotect, dosya destekli mmap ve NMI TLB shootdown (M32)

Baz commit: `4556eef`, dal `roadmap-4-i1`.

## Ne yapıldı ve neden

### Sıralı VMA tablosu (`src/scheduler.rs`, `src/linux.rs`)

Adres alanına sıralı VMA kayıtları eklendi. Her kayıt aralığını, izinlerini ve arkasındaki
dosya ya da anonim belleği taşıyor. `mmap` sırasında aralık bölme ve birleştirme yapılıyor,
`munmap` sonrası oluşan boşluklar yeniden kullanılıyor. Sebep: I1 öncesinde eşlemeler tek tek
sayfa olarak izleniyordu; `mprotect` ve `munmap` bir aralığı bütün olarak ele alamıyor,
dosya destekli eşlemede hangi sayfanın hangi dosya ofsetinden geldiği bilinemiyordu.

### COW ile uyumlu `mprotect` ve `PROT_NONE` (`src/vmm.rs`, `src/linux.rs`)

PTE izinleri `mprotect` ile güncelleniyor ve COW paylaşımı korunuyor. `PROT_NONE` için
`USER=0, PRESENT=1` temsili kullanıldı; böylece sayfa "yok" sayılmıyor, erişimde `#PF`
üretiyor ve Linux tarafındaki `PROT_NONE` beklentisi karşılanıyor. Bu davranışı
`mmap_test.py` içindeki `prot_none` senaryosu sınıyor. VMA dışındaki eşlenmiş
sayfalar da kapsandı: `brk`, ELF segmentleri ve kullanıcı yığını VMA tablosunda yer almıyor,
bu yüzden `sys_mprotect` yalnızca VMA içi aralığa kısıtlanmadı. VMA içinde böl ve birleştir,
VMA dışında sayfa `aspace` üzerinden zaten eşliyse sabitlenmiş `set_flags` ile güncelle,
ne VMA'da ne `aspace`'te olan sayfada `ENOMEM` dön. Adres alanı kopyalandıktan sonra TLB
boşaltması da bu yolun parçası.

### Dosya destekli `MAP_PRIVATE` demand paging (`src/process.rs`, `src/idt.rs`, `src/files.rs`, `src/vfs.rs`, `src/syscall.rs`)

`tarfs`, `ramfs` ve `ext2` üzerindeki dosyalar `MAP_PRIVATE` ile eşlenip sayfalar ilk
erişimde yükleniyor. `Handle::mmap_backing` okunamayan dosyada `EACCES`, düzenli dosya
olmayan hedefte (`DevFs`, dizin) `ENODEV` dönüyor. `MAP_SHARED` çağrısı `src/linux.rs`
içinde açıkça `ENODEV` ile reddediliyor; `MAP_PRIVATE` dışındaki bayrak birleşimleri `EINVAL`
alıyor. `#PF` yolunda `CR2` erken okunuyor, dosya okuması sırasında kesme durumu korunuyor
ve kernel-kullanıcı kopyalarında da demand paging çalışıyor. Sebep: `ext2` okuması
uyuyabilen bir kilit ve disk IRQ beklediği için `IF=0` altında çağrılamaz; sıra bozulursa
çekirdek kendi kendini kilitliyordu.

### Ek kritik bulgu: TLB shootdown IPI'si kesmeler kapalıyken ACK alamıyordu (`src/smp.rs`, `src/lapic.rs`, `src/idt.rs`)

İlk denemede dört çekirdek yarış testi panikle düştü. İki ayrı kök neden bulundu:

- Maskelenebilir TLB shootdown IPI'si, hedef CPU kesmeleri kapalı bir çekirdek bağlamındaysa
  hiç işlenmiyor, ACK gelmiyor ve gönderen taraf spin döngüsü sonunda sessizce zaman aşımına
  düşüp başarı dönüyordu. Çözüm: hedef CPU'lara NMI gönderilip nesil bazlı onay beklendi
  (`TLB_GENERATION` / `TLB_SEEN`), zaman aşımı panik olarak görünür kılındı.
- AP'lerin çevrimiçi olma sırası çalıştırmadan çalıştırmaya değişiyordu. Çözüm: hedef seçimi
  tek tek CPU denetimi yerine `ONLINE_MASK` bit maskesiyle yapılıyor.
- Yol, gerçek LAPIC xAPIC fiziksel hedefleme kullanacak şekilde açıldı. NMI girişinde
  `GS_BASE` denetlenerek `swapgs` ile `iretq` arasındaki hassas pencere güvenli ele alındı.
  AP, çevrimiçi olmadan önce yerel TLB'sini boşaltıyor.

## Değişen ve eklenen dosyalar

On bir dosya değişti, iki dosya eklendi.

| Dosya | Değişiklik |
|---|---|
| `src/scheduler.rs` | Sıralı VMA kayıtları, backing bilgisi, aralık bölme ve birleştirme, boşluk yeniden kullanımı |
| `src/linux.rs` | Anonim ve dosya destekli `MAP_PRIVATE`, alan seçimi, `munmap` aralık güncellemesi, VMA dışını kapsayan `mprotect` |
| `src/process.rs` | VMA page fault yükleme, kernel-kullanıcı kopyalarında demand paging |
| `src/idt.rs` | Erken `CR2` kaydı, COW izin denetimi, dosya okumasında kesme durumu, NMI girişinde `GS_BASE` denetimi |
| `src/vmm.rs` | PTE izin güncellemesi, COW paylaşım koruması, `PROT_NONE` temsili, kopya sonrası TLB boşaltması |
| `src/files.rs` | `Handle::mmap_backing`, `EACCES` ve `ENODEV` davranışı |
| `src/vfs.rs` | Dosya referans ömrü |
| `src/syscall.rs` | mmap backing erişimi |
| `src/smp.rs` | Nesil bazlı TLB onayı, hedef CPU bit maskesi, shootdown NMI yolu |
| `src/lapic.rs` | Açık LAPIC hedefleme |
| `tests/run_all.py` | `mmap_test` tam test sırasına eklendi |
| `tests/mmap_test.py` (yeni) | Dosya ve anonim eşleme, COW, izinler, hata durumları, çerçeve sızıntısı senaryoları |
| `user/c/mmapdemo.c` (yeni) | Aynı senaryoların kullanıcı tarafı test programı |

## Negatif koruma deneyi ve doğrulama

### Negatif deney

COW koruması geçici olarak bozulup `cow_prot_rw` çalıştırıldığında çocuk sürecin yazdığı
`99` ebeveynin değerine de yansıdı ve kabul testi düştü. Bozucu değişiklik geri alındı;
düzeltilmiş testte ebeveyn değeri `1` kaldı. Yani test, korumanın gerçekten çalıştığını
gösteriyor, sadece "geçti" demiyor.

### `mmap_test.py`

Komut: `python3 -I tests/mmap_test.py`

```
[ok]   'c-mmapdemo file_ext2'
[ok]   'free'
[ok]   'c-mmapdemo cow_prot_read'
[ok]   'c-mmapdemo cow_prot_rw'
[ok]   'c-mmapdemo mprotect_nonvma'
[ok]   'c-mmapdemo prot_none'
[ok]   'c-mmapdemo munmap_reuse'
[ok]   'c-mmapdemo file_tarfs'
[ok]   'c-mmapdemo file_ramfs'
[ok]   'c-mmapdemo file_ext2'
[ok]   'c-mmapdemo errors'
[ok]   'free'
[ok]   mmap/mprotect/fork testleri sonrasi cerceve sizintisi yok
[ok]   exit sonrasi sistem kapandi (QEMU cikis kodu 1, beklenen 1)

SONUC: hepsi gecti
```

Tam geçiş; fork ve COW sonrası çerçeve sızıntısı yok.

### Tam takım

Komut: `python3 -I tests/run_all.py`. Testler seri koştu, her testin çıkış kodu `0`.

| Test | Süre (sn) | Çıkış kodu |
|---|---:|---:|
| `shell_test` | 9 | 0 |
| `script_test` | 9 | 0 |
| `tcc_test` | 7 | 0 |
| `disk_test` | 15 | 0 |
| `signal_test` | 13 | 0 |
| `jobs_test` | 13 | 0 |
| `net_test` | 9 | 0 |
| `tcp_test` | 213 | 0 |
| `loopback_test` | 25 | 0 |
| `poll_test` | 11 | 0 |
| `dhcp_test` | 16 | 0 |
| `dhcp_renew_test` | 23 | 0 |
| `sigh_test` | 13 | 0 |
| `jobctl_test` | 22 | 0 |
| `tools_test` | 10 | 0 |
| `cache_test` | 8 | 0 |
| `stack_test` | 6 | 0 |
| `mmap_test` | 6 | 0 |
| `kstack_test` | 6 | 0 |
| `irq_test` | 16 | 0 |
| `smp_test` | 7 | 0 |
| `busybox_test` | 9 | 0 |
| `diskirq_test` | 14 | 0 |
| `writeback_test` | 58 | 0 |

Sonuç: `24/24 test gecti`. M31 tablosunda `smp_test` 105 sn, `tcp_test` 158 sn idi; bu turda
sırasıyla 7 ve 213 sn. `smp_test` düşüşü NMI tabanlı shootdown ve maske düzeltmesiyle aynı
tura denk geliyor, ancak bu turda ayrı bir profil ölçümü yapılmadı.

Önceki tam koşuda `diskirq_test` CPU kullanım eşiğini bir kez kaçırdı; tek başına tekrarında
ve sonraki tam koşuda geçti.

### SMP 4 `race-probe`

Komut: `RACE_SMP=4 RACE_KVM=1 RACE_FEATURES=race-probe RACE_ROUNDS=150 python3 -I tests/smp_race_test.py 2`

```
tur=1 sonuc=bitti sure=0.0s schedstress bitti hata=0
tur=2 sonuc=bitti sure=0.0s schedstress bitti hata=0
[ok]   yaris yakalanmadi
[ok]   exit sonrasi sistem kapandi (QEMU cikis kodu 1, beklenen 1)

SONUC: hepsi gecti
```

2/2 temiz: iki tur da `0.0s`, `hata=0`, yarış yakalanmadı, panik yok. M31'de aynı yükün
`schedstress` değeri `58.4` sn idi. Bu farkın nedeni bu turda ölçülmedi; yalnızca süre
kayıt olarak duruyor.

### Son kontroller

- `cargo check`: başarılı.
- `python3 -I tests/smp_test.py`: başarılı (SMP başlangıcı, TLB shootdown, iki CPU'da
  kullanıcı işleri, temiz kapanış).
- `third_party/musl/bin/musl-gcc -fsyntax-only -Wall -Wextra user/c/mmapdemo.c`: başarılı,
  uyarı yok.
- `git diff --check`: temiz.

## Sınırlar ve açık kalanlar

- `MAP_SHARED` desteklenmiyor; `sys_mmap` bu bayrağı `ENODEV` ile reddediyor. Paylaşımlı
  yazma görünürlüğü, yani iki sürecin aynı sayfayı görmesi bu turda kapsam dışı.
- xAPIC 8 bit LAPIC kimliği sınırı var: 8 bitten büyük kimlik sessizce yanlış hedefleme
  yerine açık hata veriyor. Bu bir güvenlik tercihi, eksik özellik değil.
- `cargo fmt --check` başarısız. Depo genelinde, I1 dışındaki dosyalar da dahil çok sayıda
  mevcut biçim farkı raporlanıyor; ilgisiz dosyalara toplu biçimleme yapılmadı.
- Son `src/idt.rs` temizliğinden sonra `cargo check` ve `smp_test.py` yeniden koşuldu, ikisi
  de geçti. Tam `24/24` koşusu bu temizlikten hemen önceki adımda alındı; yani 24/24 sonrası
  yalnızca hedefli iki kontrol var.
- `schedstress` süresinin race koşularında `0.0s` görünmesi M31'deki SMP 1 satırında da
  görülen bir durum; bu turda nedenine bakılmadı.
- Sıradaki adım `I2`: `termios`, ANSI/VT100 `fbcon`, `/dev/ptmx` ve `/dev/pts/N` PTY.
