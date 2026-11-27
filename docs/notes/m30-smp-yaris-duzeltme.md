# schedule() SMP yarışı: düzeltme

Baz commit: `35a2d29` (m29 deneyi). Yarışın kanıtı ve ölçümler `m29-smp-yaris.md`'de.

## Kök neden

`sleep`, `sleep_unless`, `block_current`, `exit`/`exit_process` görevin durumunu SCHEDULER kilidi
altında değiştirip kilidi bırakır; `schedule()` sonra gelir ve görevin `rsp`'si ancak
`switch_context` içinde (`mov [rdi], rsp`) kaydedilir. Kilit bırakıldığı andan bu yazmaya kadar
görev hâlâ kendi CPU'sunda kod çalıştırıyor ama artık `Ready`/uygun durumdadır ve `rsp` alanı
bayattır. Seçim döngüsü yalnızca `state` ve `pinned_cpu`'ya baktığı için başka bir CPU görevi
seçip **aynı yığınla ikinci kez** çalıştırabiliyordu.

İkinci yarı: aynı pencerede görev ölmüşse (`state == Dead`) `reap()` onu `retain` ile listeden
çıkarıp `Box`'ını ve `KernelStack`'ini serbest bırakabiliyordu; `switch_context` o zaman serbest
belleğe `rsp` yazıyordu.

Bu turdaki ek kanıt: `race-widen` ile açılışta `reap` probe'u tetiklendi ve görevin durumu
`id=9 on_cpu` alanıyla birlikte `Some(3)` çıktı — yani ölü görev hâlâ CPU 3'ün üzerindeyken
`current[3]` başka bir görevi gösteriyordu. Probe'un `currents` kontrolü de bu yüzden yanlış
tarafı gösteriyordu (aşağıdaki `current` değişikliğinin sebebi).

## Vec işaretçisi şüphesi: değil

Orkestratörün şüphesi (`old_rsp = &raw mut scheduler.tasks[current_index].rsp` bir `Vec`
elemanına işaret ediyor, kilit dışında kullanılıyor) **geçerli değil**: `tasks` alanı
`Vec<Box<Task>>` (`scheduler.rs:205`), elemanlar `Box::new(...)` ile ekleniyor (`:280`, `:297`).
`tasks[i].rsp` ifadesi `Box` üzerinden çözülüp heap'teki `Task`'ın içine bakar; `Vec` yeniden
ayrılsa da, `retain` elemanları kaydırsa da bu adres taşınmaz. Yani yanlış göreve yazma yok.

Gerçek tehlike aynı pencerede farklıydı: `retain` ölü görevin `Box`'ını düşürüp belleği serbest
bırakabiliyordu (serbest bırakılmış belleğe yazma). Bu, `on_cpu` ertelemesiyle kapandı.

## Çözüm

Linux'un `on_cpu` + `finish_task_switch` modeli:

- `Task.on_cpu: Option<usize>`: görevi seçen CPU. Seçimde (kilit altında) yazılır; açılışta boot
  görevi ve AP'lerin boşta görevleri için başlangıç değeri verilir.
- `finish_task_switch()`: gelen görevin bağlamında, `switch_context` dönüşünde çağrılır. Bu CPU'nun
  bıraktığı görevin `on_cpu`'sunu temizler. İlk kez çalışan görevler `switch_context`'ten
  dönmediği için aynı çağrı üç giriş yolunda da var: `schedule()` dönüşü, `task_start` (çekirdek
  thread'i) ve `syscall::user_start` (ring 3 süreci; tek satır `call finish_task_switch`).
- CPU başına kayıt `Scheduler.switching: [Option<(u64, u64)>; MAX_CPUS]` — (bırakılan, geçilen).
  `PerCpu` alanı eklemeye gerek kalmadı: o yapı `gs:[16]` ile asm'den okunuyor ve offset assert'leri
  var, dokunmamak daha güvenli.
- Seçim döngüsü başka CPU'nun `on_cpu`'su olan görevi atlar (`free` koşulu).
- `reap()` `on_cpu` olan ölü görevi serbest bırakmaz.
- **`current[cpu]` ve `PER_CPU.current_task_id` artık `finish_task_switch`'te ilerliyor.** Eskiden
  switch'ten önce ilerletiliyordu; bu, "bu CPU şu an şu görevi koşuyor" bilgisini yanlış yapıyor,
  `reap`'teki `currents` korumasını ve race-probe'un aynı kontrolünü etkisizleştiriyordu. `grep`
  ile doğrulandı: `PER_CPU.current_task_id` başka hiçbir yerde okunmuyor; `current[cpu]`'yu
  okuyanların hepsi (syscall, sinyal, `exit`) `finish_task_switch` sonrasında çalışıyor.
- BKL devri (`prev_bkl`/`next_bkl`) değişmedi; `finish_task_switch` BKL almıyor, yani
  BKL → SCHEDULER sırası korunuyor.
- `switching` kaydı üzerine yazılırsa giden görev sonsuza kadar `on_cpu` kalırdı; bunu
  `debug_assert!` yakalıyor. `race-probe`/`race-widen` kontrollerine dokunulmadı.

## Değişen yerler

`src/scheduler.rs`: `Task.on_cpu`, `Scheduler.switching`, `reap`, yeni `finish_switch`,
`finish_task_switch`, `task_start`, `init`, `init_ap`, `spawn_thread`, `spawn_user`,
`schedule()` (seçim koşulu, switch bloğu, dönüş). `src/syscall.rs`: `user_start` tek satır.

## Doğrulama

```
$ cargo build                      -> Finished `dev` profile ... (uyarı yok)
$ cargo build --features race-probe -> Finished `dev` profile ... (uyarı yok)

$ RACE_SMP=4 RACE_KVM=1 RACE_FEATURES=race-widen RACE_ROUNDS=150 python3 -I tests/smp_race_test.py 2
tur=1 sonuc=bitti sure=61.4s schedstress bitti hata=0
tur=2 sonuc=bitti sure=62.8s schedstress bitti hata=0
[ok]   yaris yakalanmadi
[ok]   exit sonrasi sistem kapandi (QEMU cikis kodu 1, beklenen 1)
SONUC: hepsi gecti

$ python3 -I tests/run_all.py smp_test         -> gecti  smp_test  132 sn (cikis 0)
$ python3 -I tests/run_all.py shell_test signal_test jobs_test
DUSTU  shell_test    8 sn | gecti  signal_test 13 sn | gecti  jobs_test 12 sn
$ python3 -I tests/run_all.py diskirq_test writeback_test
DUSTU  diskirq_test 11 sn | DUSTU  writeback_test 42 sn
```

Düşen 3 test bu çalışma ağacında **düzeltmeden bağımsız**: `third_party/` (musl/tcc/busybox) yok,
`run.sh` "musl yok, C programlari atlandi" diyor; hatalar `c-hello`/`c-sys` "komut bulunamadi" ve
`sum /data/t|/data/wb`: `/bin/tcc` gerektiren adımlar. Aynı üç test baz commit'te (değişiklik
`git stash` ile kenara alınarak) koşuldu, **birebir aynı satırlarla** düştü (`/tmp/rustos-base/*.log`).

Ortam notu: bu oturumda `RUSTUP_TOOLCHAIN=1.100.0` ve `python3` bir mise shim'i; 1.100.0'da
`x86_64-unknown-none` hedefi kurulu değil, shim değişkeni 1.100.0'a sıfırlıyor. Testler
`env RUSTUP_TOOLCHAIN=1.99.1 /usr/bin/python3 -I ...` ile koşuldu (hedefi kurulu tek toolchain).

## Ölçüm (M30)

SMP 4, KVM, 6 işçi, 500 tur, açılış başına 2 tur. Kollar sırayla koştu (M29'da aynı anda).

| Kol | Temiz açılış | Panikler |
|---|---|---|
| yoklamasız | 7/8 | `uyku suresi beklenmedik: 59 tick` ×1 (schedtest.rs:64) |
| race-probe | 7/8 | `uyku suresi beklenmedik: 59 tick` ×1 (schedtest.rs:64) |

- Temiz 14 açılışın hepsinde `schedstress` iki turu `hata=0` ile bitirdi; açılış süreleri 378-413 sn.
  Yarış paniği, BKL DEADLOCK, GPF ve sayfa hatası hiç çıkmadı; M29'da aynı yüklerde bu paniklerin
  hepsi görülmüştü.
- İki düşüş de yarış değil, `schedtest.rs:64` süre kontrolünün yanlış pozitifi; ikisi de açılışta,
  stres testine gelmeden düştü. `start` görev başlatıldıktan sonra okunduğu için uyuyan görev başka
  CPU'da ilk uykusuna girmeden saat okunabiliyordu. Bu commit'te düzeltildi: `start` artık `spawn`'dan
  önce okunuyor.
- Sınır: örnek küçük (kol başına 8 açılış) ve kollar sırayla koştu; M29'un eşzamanlı koşusuyla
  birebir aynı maruz kalma değil.

## Açık kalanlar

- BKL DEADLOCK panikleri: yarışın sonucu olduğu **hipotezi** güçlendi (aynı görev iki CPU'da
  koşarken görev başına `bkl_depth` muhasebesi iki kez uygulanıyordu): M30 ölçümünde 14 temiz
  açılışta hiç görülmedi. Nedensellik yine de kanıtlanmadı.
- SMP 4'ün SMP 1'e göre yavaşlığı incelenmedi (KVM'siz TCG açılışları bu ortamda zaten 1-2 dk).
- `schedtest.rs:64`: **düzeltildi.** `start = pit::ticks()` görev başlatıldıktan sonra okunuyordu ve
  yük altında "uyku suresi beklenmedik" yanlış pozitifi veriyordu (M30'da 16 açılışın 2'si). `start`
  artık `spawn`'dan önce okunuyor; 60..90 aralığı ve 3x20 tick değişmedi.
