# SMP Kilitleme ve Görev Çalıştırma: Büyük Çekirdek Kilidi (BKL) ve AP Zamanlayıcı (H6b)

## 1. Ne yapıldı

- **Büyük Çekirdek Kilidi (BKL - Big Kernel Lock):**
  - `src/bkl.rs`: Linux 2.6 tarzı, görev ve çekirdek başına derinlik sayan (`bkl_depth`) BKL altyapısı kuruldu.
  - Ring 3 kullanıcı alanı tamamen kilitsizdir; iki çekirdekte eşzamanlı olarak tam paralellikle çalışır.
  - Çekirdek kipine girişlerde (`syscall_entry`, `isr_common`, `signal_return_asm`) `bkl_lock` ile kilit alınır; çekirdekten çıkışlarda (`syscall_exit_path`, `bkl_unlock_isr`, `signal_return_asm`) `bkl_unlock` ile kilit bırakılır.
  - Kilit re-entrant'tır: aynı CPU çekirdek içindeyken (ör. syscall sırasında kesme gelmesi) derinlik sayacı artar, en dıştaki çıkışta donanım kilidi serbest bırakılır.
- **Per-Task BKL Derinliği ve Bağlam Değişimi Kilit Devri (Handoff):**
  - `src/smp.rs`: `PerCpu` yapısına `pub bkl_depth: u32` (offset 32) eklendi ve `offset_of!` ile derleme zamanında doğrulandı.
  - `src/scheduler.rs`: `Task` yapısına `pub bkl_depth: u32` alanı eklendi (Boot görevi = 1, kullanıcı süreçleri = 1, çekirdek thread'leri ve idle görevleri = 0).
  - Bağlam değişimi (`schedule()`):
    - Görev uyurken veya preemption ile bırakılırken `prev_bkl > 0` ise `switch_context` öncesinde BKL geçici olarak `raw_unlock` edilir.
    - Yeni görev uyandığında (`switch_context` dönüşünde) `cur_bkl > 0` ise BKL yeniden `raw_lock` edilir.
    - **CPU Göçü (Migration) Tuzağı Çözümü:** Bir görev CPU 0'da uyuyup CPU 1'de uyandığında, derleyicinin yığında sakladığı yerel `cpu_id` değişkeni 0 kaldığından yanlış CPU'nun derinliğine bakılıp kilidin geri alınmaması riski vardı. `switch_context` sonrasında `smp::current_cpu_id()` dinamik olarak yeniden okunarak bu hata tamamen önlendi.
- **Kullanıcı Başlangıç Trambolini (`user_start`):**
  - `src/syscall.rs`: Ring 3'e ilk kez çıkacak kullanıcı süreçleri (`spawn_user`) için asm `user_start` trambolini eklendi (`call bkl_raw_lock; jmp syscall_exit_path`). Böylece yeni doğan süreçler doğrudan `syscall_exit_path` üzerinden güvenle `bkl_unlock` yapıp Ring 3'e kilitsiz olarak çıkar.
- **AP'de Görev Zamanlama ve Paralellik:**
  - `src/smp.rs` ve `src/scheduler.rs`: Her AP açılışında kendi bağımsız idle görevini kurar (`init_ap`) ve `idle_loop` içinde kesmelerle hazır görevleri paylaşımlı görev kuyruğundan alıp çalıştırır.
  - `SYS_GETCPU` (309) sistem çağrısı eklenerek kullanıcı süreçlerinin o an koştukları CPU çekirdeğini sorgulayabilmesi sağlandı.
  - `user/src/bin/spinwork.rs`: SMP paralel hesaplama testi için yoğun döngü çalıştıran ve başladığı/bittiği CPU'yu bildiren kullanıcı programı yazıldı.

## 2. Nasıl doğrulandı

- **SMP Paralel Görev Testi (`tests/smp_test.py`):**
  - QEMU `-smp 2` altında kabuktan iki eşzamanlı hesaplama süreci başlatıldı: `spinwork 10000000 & spinwork 12000000`.
  - Süreçlerin biri `cpu=0` diğeri `cpu=1` üzerinde olmak üzere iki CPU'da tamamen paralel çalıştığı ve her ikisinin de başarıyla bittiği doğrulandı (`kullanici gorevleri her iki CPU'da da calisti (SMP paralel ilerleme)`).
  - Ek çekirdeğin nabız sayacının ve LAPIC zamanlayıcı vuruşlarının düzenli arttığı, ağ ve kabuk işlemlerinin (`ping`, `echo`) SMP altında sorunsuz çalıştığı teyit edildi.
- **Tam Regresyon Paketi (`tests/run_all.py`):**
  - Tüm test paketi (23/23 test) firesiz geçti:
    - `shell_test`, `script_test`, `tcc_test`, `disk_test`, `signal_test`, `jobs_test`, `net_test`, `tcp_test`, `loopback_test`, `poll_test`, `dhcp_test`, `dhcp_renew_test`, `sigh_test`, `jobctl_test`, `tools_test`, `cache_test`, `stack_test`, `kstack_test`, `irq_test`, `smp_test`, `busybox_test`, `diskirq_test`, `writeback_test`.
- **Kök Neden Düzeltmeleri ve Negatif Kontroller:**
  - `smp::init()` içindeki döngüde CPU 0'ın AP beklerken `raw_unlock()` / `raw_lock()` yapması yerine `bkl_unlock()` / `bkl_lock()` yapması sağlandı; böylece bekleme anında gelen kesmelerin kilidi doğru alıp bırakması garanti edildi.
  - Çekirdek thread'lerinin (`spawn_thread`) `bkl_depth = 0` ile başlatılması sağlanarak `busy_b` gibi arka plan döngülerinin diğer CPU'nun zamanlayıcısını kitlemesi önlendi.

## 3. Bilinen sınırlar ve sıradaki adım

- Çekirdek içi işlemler tek bir Büyük Çekirdek Kilidi (BKL) altındadır; çekirdek içi ölçeklenebilirlik (fine-grained locking) H6c konusudur.
- Sıradaki adım **H6c**: İnce taneli kilitler, TLB shootdown (IPI tabanlı) ve çok çekirdek kararlılık stres testleri (`boot-hunt.py`).
