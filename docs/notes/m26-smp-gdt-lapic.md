# SMP Temeli: CPU Başına GDT/TSS, swapgs ve Yerel APIC (H6a)

## 1. Ne yapıldı

- **CPU başına GDT ve TSS:**
  - `src/gdt.rs` içinde statik tekil `GDT`, `TSS` ve çift hata yığını yerine `MAX_CPUS = 8` kapasiteli `GDT_TABLE`, `TSS_TABLE` ve `DOUBLE_FAULT_STACKS` dizilerine geçildi.
  - Her çekirdek kendi GDT'sini (`lgdt`) ve kendi TSS tanımlayıcısını (`ltr 0x28`) yükler (`gdt::init_cpu(cpu_id)`).
  - Ring 3'ten Ring 0'a kesme/istisna dönüşünde donanımın geçeceği çekirdek yığını (`TSS.rsp[0]`) çekirdek bazında ayrıştırıldı.
- **Per-CPU veri yapısı ve `swapgs` disiplini:**
  - `src/smp.rs` içinde 32 baytlık `PerCpu` yapısı tanımlandı (`kernel_rsp: u64`, `user_rsp_scratch: u64`, `cpu_id: u32`, `lapic_id: u32`, `current_task_id: u64`). Yapının alan ofsetleri `offset_of!` derleme zamanı assertion'ları ile sabitlendi.
  - Çekirdek kipinde (Ring 0) `MSR_GS_BASE` o CPU'nun `PerCpu` yapısını gösterir. Kullanıcı kipinde (Ring 3) `MSR_GS_BASE` 0'dır; çekirdek adresi `MSR_KERNEL_GS_BASE` içinde saklanır.
  - `syscall_entry` ve `syscall_exit_path` artık global statik değişkenler (`SYSCALL_KERNEL_RSP`, `SYSCALL_USER_RSP`) yerine `swapgs` ile `gs:[8]` (kullanıcı rsp saklama) ve `gs:[0]` (görev çekirdek yığını) kullanır. Böylece sistem çağrısı giriş/çıkış yolu tamamen re-entrant ve çok çekirdek güvenli oldu.
  - Ring 3'e dönen veya Ring 3'ten gelen tüm yollar (`isr_common`, `signal_return_asm`, `syscall_exit_path`) `swapgs` ile simetrik hale getirildi.
- **Yerel APIC (Local APIC / LAPIC) ve periyodik zamanlayıcı:**
  - `src/lapic.rs`: `IA32_APIC_BASE` MSR'ından (0x1B) fiziksel taban adresi (`0xFEE00000`) okunup `vmm` üzerinden çekirdek adres alanına eşlendi.
  - SVR (0xF0) üzerinden APIC yazılımsal olarak etkinleştirildi ve sahte (spurious) kesme vektörü 255'e (`VECTOR_SPURIOUS`) bağlandı. TPR (0x80) 0 yapılarak tüm kesmeler kabul edildi.
  - LAPIC zamanlayıcısı BSP açılışında PIT vuruşları (50 ms) üzerinden kalibre edildi (10 ms = ~625.000 vuruş).
  - Vektör 48 (`VECTOR_LAPIC_TIMER`): LAPIC zamanlayıcısı periyodik kipte her 10 ms'de bir kesme üretir. BSP'de `scheduler::on_tick()`, AP'de `ap_ticks` sayacını artırır.
  - AP açılışında (`ap_main`) her ek çekirdek kendi `PerCpu`sunu, `gdt::init_cpu`, `idt::init_cpu`, `lapic::init_cpu` ve `lapic::start_timer_ap` çağırarak bağımsız bir CPU olarak ayağa kalkar.
- **Kullanıcı arayüzü ve araçlar:**
  - `cpuinfo` aracı ve `SYS_CPUINFO` sistem çağrısı genişletilerek AP'nin LAPIC zamanlayıcı vuruşlarını (`ap_vurus`) raporlaması sağlandı.

## 2. Nasıl doğrulandı

- `tests/smp_test.py`:
  - Açılış günlüğünde LAPIC'in hazır olduğu, zamanlayıcının kalibre edildiği (`lapic zamanlayici: 10 ms = ...`) ve ek çekirdeğin çalıştığı doğrulandı.
  - `cpuinfo` çağrılarak ek çekirdeğin hem nabız sayacının hem de LAPIC periyodik zamanlayıcı vuruşlarının (`ap_vurus`) düzenli olarak arttığı teyit edildi.
  - Ağ ve kabuk stabilitesi doğrulandı (`echo`, `ping`).
- **Tam Regresyon (`tests/run_all.py`):**
  - 23/23 testin tamamı firesiz geçti (`shell_test`, `script_test`, `tcc_test`, `disk_test`, `signal_test`, `jobs_test`, `net_test`, `tcp_test`, `loopback_test`, `poll_test`, `dhcp_test`, `dhcp_renew_test`, `sigh_test`, `jobctl_test`, `tools_test`, `cache_test`, `stack_test`, `kstack_test`, `irq_test`, `smp_test`, `busybox_test`, `diskirq_test`, `writeback_test`).
- **Negatif kontroller (kod bilerek bozulup yakalandı):**
  - LAPIC zamanlayıcısı AP'de başlatılmadığında: `smp_test.py` `ap_vurus` sayacının artmadığını (0 -> 0) anında yakaladı.
  - `syscall_entry` içindeki `swapgs` kaldırıldığında: Kullanıcı kipi `gs=0` ile sistem çağrısına girdiği için `PAGE FAULT adres=0x8 error_code=0x2` ile çöktü ve test düşürüldü.
  - `signal_return_asm` içinde `swapgs` eksikliği: `sigh_test.py` ve `busybox_test.py` içindeki sinyal dönüşlerinde anında yakalandı, düzeltildi.

## 3. Bilinen sınırlar ve sıradaki adım

- AP henüz görev zamanlayıcısına (scheduler) dahil edilmemiştir; yalnızca `ap_main` içinde boşta dönerken kendi LAPIC kesmelerini karşılamaktadır.
- Sıradaki adım **H6b**: Büyük Çekirdek Kilidi (BKL) entegrasyonu, AP'nin kuyruktan görev seçip çalıştırması ve 2 CPU'da eşzamanlı kullanıcı alanı paralel işlemi.
