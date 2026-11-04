# M4: görevler ve scheduler

## Ne yapıldı

- `src/scheduler.rs`: Kernel thread'leri, bağlam değişimi (`switch_context`, assembly), `spawn`, `exit`, `sleep` ve zamanlayıcı kesmesiyle çalışan round-robin scheduler.
- `src/schedtest.rs`: Açılışta çalışan scheduler testleri.
- `idt.rs`: Timer kesmesi EOI gönderdikten sonra `scheduler::on_tick()` çağırır.

## Neden böyle

- Her görevin kendi kernel yığını (64 KiB, heap'ten) ve kaydedilmiş `rsp` değeri var. Açılış akışı 0 numaralı görev olur ve Limine'in yığınında kalır.
- Bağlam değişimi yalnızca "callee-saved" yazmaçları (rbx, rbp, r12-r15) kaydeder. Diğerlerini çağıran fonksiyon zaten kaydetmiştir (System V ABI); `switch_context` normal bir fonksiyon çağrısı gibi göründüğü için gerisi gerekmez. Sonda `ret` ile geri yüklenen `rsp`'nin üstündeki dönüş adresine atlanır.
- Yeni görev, `switch_context`'in "geri yüklediği" sahte bir çerçeveyle başlar: sıfırlanmış yazmaçlar, `r12`'de giriş fonksiyonu ve dönüş adresi olarak `task_trampoline`. Trampoline `r12`'yi argüman yapıp Rust'taki `task_start`'ı çağırır; o da kesmeleri açar, görevi çalıştırır, bitince `exit` der.
- Yığın hizalaması: `task_trampoline` 16'ya hizalı `rsp` ile başlar, böylece `call` anında ABI'nin istediği hizalama sağlanır.
- Preemption: Timer kesmesi geldiğinde `interrupt_handler` içinden `schedule()` çağrılır; yeni görevin yığınına geçilir. Eski görevin yığınında kesme çerçevesi ve `interrupt_handler`'ın dönüş zinciri durur; bu görev tekrar seçildiğinde `switch_context` oradan döner, `isr_common` yazmaçları geri yükleyip `iretq` ile kesilen kodun devamına geçer. EOI'yi bağlam değişiminden önce göndermek zorundayız, yoksa PIC başka kesme vermez.
- Kilit: `schedule()` kilidi bırakıp sonra `switch_context` çağırır; yeni görev aynı kilidi isterse kilitlenmemek için. Kilit tutulurken kesmeler kapalı olduğundan (M2'deki `SpinLock`) bir görev kilidi tutarken preempt edilemez.
- Ölü görevler: Bir görev kendi yığınında çalışırken yığınını serbest bırakamaz. `exit` görevi `Dead` işaretleyip başka göreve geçer; sonraki `schedule()` çağrısında `reap` ölü görevleri listeden çıkarır ve yığınları heap'e döner.
- `sleep`: Görev `Sleeping(uyanma_tick'i)` olur. Scheduler her turda uyanma zamanı gelmiş olanları `Ready` yapar. Açılış görevi uyuyamaz; böylece her zaman çalıştırılabilir bir görev vardır.

## Nasıl doğrulandı (QEMU'da)

- Kendiliğinden vazgeçmeyen iki sayaç döngüsü (busy-a, busy-b) 500 ms boyunca birlikte ilerledi (her biri ~1 milyon artış). Bu, zamanlayıcının görevleri kesip değiştirdiğini kanıtlar.
- `STOP` bayrağıyla görevler döngüden çıkıp `exit` ile bitti; canlı görev sayısı 1'e düştü.
- `sleep(20)` x 3 yapan görev 61 tick'te bitti (60 beklenir).
- Tüm görevler bittikten sonra heap'in boş bayt ve blok sayısı başlangıçla aynı (yığınlar geri döndü, sızıntı yok).
- Negatif kontrol: `on_tick()` çağrısı geçici olarak kapatılınca test `a=0 b=0` ile başarısız oldu; geri alınınca geçti.

## Bilinen sınırlar

- Öncelik, bloklayan G/Ç, senkronizasyon ilkelleri (mutex, semafor) ve görev bekleme (`join`) yok.
- Tek çekirdek. Çok çekirdekte `switch_context` ve kilitler yeniden düşünülmeli.
- Kernel yığınlarında guard page yok; yığın taşması komşu belleği bozar.
- FPU/SSE durumu görevler arasında kaydedilmiyor. Kernel kodu bu durumda float/SSE kullanmamalı (target'ın varsayılanı bunu zaten kapatır).
