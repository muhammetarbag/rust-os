# Çoklu Çekirdek Kararlılığı: IPI TLB Shootdown ve Çalışma Kuyrukları (H6c)

## 1. Ne yapıldı

- **IPI Tabanlı TLB Shootdown (`VECTOR_IPI_TLB = 50`):**
  - Çok çekirdekli sistemlerde bir çekirdeğin sayfa tablosunda yaptığı değişikliklerin (sayfa eşleme, izin değiştirme, COW çözme veya unmap) diğer tüm çekirdeklerin donanımsal TLB önbelleklerinde anında güncellenmesini sağlayan IPI (İşlemciler Arası Kesme) protokolü kuruldu.
  - `src/lapic.rs`: ICR (Interrupt Command Register) üzerinden gönderici hariç tüm çekirdeklere kesme yollayan `send_ipi_all_excluding_self(vector)` ve `send_tlb_ipi()` eklendi. ICR gönderiminden önce teslimat durumu biti (`read(REG_ICR_LOW) & (1 << 12)`) kontrol edilerek donanım meşguliyeti beklendi.
  - `src/smp.rs`:
    - `tlb_shootdown(vaddr: u64)`: Hedef adresi `TLB_TARGET_VADDR` içine yazar, onay sayacını (`TLB_ACK_COUNT`) sıfırlar, IPI fırlatır ve tüm çevrimiçi AP'lerin onaylamasını (`TLB_ACK_COUNT >= targets`) döner kilit (`TLB_LOCK`) koruması altında bekler. `vaddr == 0` ise tüm adres alanını (CR3 yeniden yükleme), aksi halde `invlpg` çalıştırır.
    - `handle_tlb_ipi()`: Diğer çekirdeklerden gelen kesmeyi işler; hedef adresi yerel TLB'den geçersizleştirip `TLB_ACK_COUNT.fetch_add(1)` verir.
  - `src/vmm.rs`: `invalidate(virt)` işlevi artık doğrudan `crate::smp::tlb_shootdown(virt)` çağırarak sanal bellek yönetimini çok çekirdeğe tam uyumlu hale getirdi.

- **Çekirdek Çalışma Kuyrukları (`src/workqueue.rs`):**
  - Kesme işleyicileri veya kritik spin kilitler altındaki kodların bloklanmadan ya da uzun süren işleri doğrudan yapmadan erteleyebilmesi için çekirdek içi asenkron iş kuyruğu mimarisi kuruldu.
  - `Work` enum'u (`Simple(fn())`, `WithArg(fn(usize), usize)`, `Boxed(Box<dyn FnOnce() + Send>)`) ile esnek iş türleri tanımlandı.
  - `WORK_QUEUE: SpinLock<VecDeque<Work>>` ve `WORK_WAIT: WaitQueue` mekanizmasıyla arka plan `kworker` iş parçacığı (`kworker_loop`) başlatıldı.
  - `queue_work()` ile işler kuyruğa atıldığında `kworker` uyanır ve işleri FIFO sırasıyla asenkron olarak tüketir.

- **Kesme Girişlerinde Kilitlenme (Deadlock) Önleme ve BKL İyileştirmesi:**
  - `src/idt.rs`:
    1. **Ring 0 Kesmelerinde BKL Atlama:** Çekirdek kipi (Ring 0) içindeyken kesme geldiğinde BKL alınmaz (`test byte ptr [rsp + 144], 3; jz 1f`). Çekirdek içi kodlar zaten seri çalıştığından ve BKL tutabildiğinden, çekirdek içi kesmelerde tekrar kilit almaya çalışmak karşılıklı kilitlenmelere (deadlock) yol açıyordu.
    2. **Ring 3'ten Gelen TLB IPI'larında BKL Muafiyeti:** Kullanıcı kipi (Ring 3) kesmelerinde kural olarak BKL alınırken, `VECTOR_IPI_TLB` (50) bundan muaf tutuldu (`cmp qword ptr [rsp + 120], 50; je 3f`). Bir çekirdek syscall içinde BKL tutarken sayfa eşleyip AP'den TLB onayı beklediğinde, AP'nin Ring 3'teyken TLB kesmesi alıp BKL spin'ine girmesi ve bu yüzden onay verememesi şeklindeki ölümcül deadlock ortadan kaldırıldı.

- **Test ve Entegrasyon:**
  - `src/schedtest.rs`: Açılışta `smp::tlb_shootdown(0x1000)` çağrısıyla IPI protokolü doğrudan test edildi.
  - `src/workqueue.rs`: `workqueue::test()` ile `kworker`'ın arka planda iş yürüttüğü ve atomik bayrağı tetiklediği doğrulandı.

## 2. Nasıl doğrulandı

- **Çok Çekirdekli Paralel Görev Testi (`tests/smp_test.py`):**
  - QEMU `-smp 2` altında `spinwork 10000000 & spinwork 12000000` ile iki CPU'da eşzamanlı kullanıcı alanı paralel ilerlemesi, `cpuinfo` nabız artışı ve LAPIC zamanlayıcı vuruşları başarıyla test edildi.
- **Çok Çekirdek Kararlılık Testi (`tools/boot-hunt.py`):**
  - `python3 tools/boot-hunt.py 2 10 90 "-smp 2"` ile `-smp 2` altında ardışık açılışlar denendi ve 0 kilitlenme (`takilma=0`) ile sistemin kararlılığı kanıtlandı.
- **Tam Regresyon Paketi (`tests/run_all.py`):**
  - Tüm test paketi (23/23 test) firesiz geçti:
    - `shell_test` (9s), `script_test` (9s), `tcc_test` (7s), `disk_test` (15s), `signal_test` (13s), `jobs_test` (19s), `net_test` (9s), `tcp_test` (181s), `loopback_test` (34s), `poll_test` (11s), `dhcp_test` (16s), `dhcp_renew_test` (23s), `sigh_test` (14s), `jobctl_test` (22s), `tools_test` (9s), `cache_test` (8s), `stack_test` (6s), `kstack_test` (6s), `irq_test` (16s), `smp_test` (105s), `busybox_test` (9s), `diskirq_test` (12s), `writeback_test` (54s).

## 3. Bilinen sınırlar ve sıradaki adım

- Roadmap-3 kapsamındaki H0-H6 maddelerinin tamamı (test koşucusu, poll/select, kabuk betikleri, busybox, ağ cilası, disk kesmesi & fsync, gerçek SMP) başarıyla tamamlandı.
