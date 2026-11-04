# Sağlamlaştırma: yığınlar, kesme tabanlı ağ G/Ç, ikinci çekirdek

Bu not F maddesinin parçalarını sırayla toplar; her parçanın ayrı testi var.

## F1. Kullanıcı yığınının isteğe bağlı büyümesi

### Ne yapıldı
- Süreç yığını artık başlangıçta yalnızca 16 sayfa (64 KiB) eşlenir (eskiden 64 sayfa = 256 KiB sabit). Yığın bölgesindeki (en çok 8 MiB: `USER_STACK_TOP`'tan aşağı 2048 sayfa) eşli olmayan bir sayfaya erişim sayfa hatası verir; `process::handle_stack_growth` sayfayı sıfırlı olarak eşler ve komut yeniden denenir.
- Yanlış işaretçileri büyümeden ayırmak için Linux'un sezgisi: erişilen adres `rsp`'nin 64 KiB + 256 bayttan fazla altındaysa büyüme yapılmaz (gerçek hata).
- Çekirdeğin kullanıcı yığınına yazması (örn. 512 KiB'lık yerel diziye `read`) `for_each_chunk` içinde eşli olmayan yığın sayfası bulursa aynı büyütmeyi yapar; aksi halde `EFAULT` olurdu.
- 8 MiB sınırını aşan özyineleme eskisi gibi sayfa hatasıyla (SIGSEGV; işleyici kurulmamışsa süreç sonlanır) biter.

### Nasıl doğrulandı (`tests/stack_test.py`, musl `c-stackdemo`, yeni `free` aracı)
- 1, 2 ve 6 MiB derinliğinde özyineleme (her çerçeve ~4 KiB; 64 KiB'lik başlangıçtan çok büyük) tamamlandı. `read`in büyütmesi (`c-stackdemo buffer`): 512 KiB'lık yerel diziye boru okuması çalıştı. 12 MiB'lık özyineleme `sayfa hatasi` ile öldü (`[cikis kodu 142]`), kabuk sağlam kaldı.
- Bellek sızıntısı yok: Her iki durumda da (büyüyen süreç normal bitince, taşıp ölünce) `free` çıktısındaki boş çerçeve sayısı başlangıçla aynı.
- Negatif kontrol: `handle_stack_growth` bilerek kapatılınca dört adım düştü (1/2/6 MiB ve `buffer`).

### Sınırlar
- Yığın küçülmez (büyüyen sayfalar süreç bitene kadar kalır). Yığının altında koruma aralığı (guard gap) yok; 8 MiB sınırının altı başka bir eşlemeyle çakışmaz çünkü mmap bölgesi çok uzakta (`0x1000_0000_0000`). `ulimit -s` benzeri ayar yok (8 MiB sabit). `fork` edilen çocuk, ebeveynin büyümüş sayfalarını COW olarak miras alır, sonrası kendi büyür.

## F2. Çekirdek yığınlarına koruma sayfası ve taşma tespiti

### Ne yapıldı
- `src/kstack.rs`: Her görevin 64 KiB'lik çekirdek yığınının hemen altındaki 4 KiB'lik sayfanın eşlemesi `vmm::unmap` ile kaldırılır (yığın heap'ten ayrılıyor; heap 4 KiB sayfalarla eşli olduğu için tek sayfa kaldırılabilir). Yığın serbest bırakılırken (`Drop`) sayfa heap'e dönmeden önce geri eşlenir (ayırıcı serbest blok başlığını oraya yazabilir). TLB, `vmm::flush_page` ile koşulsuz geçersiz kılınır.
- Koruma sayfası adresleri kilitsiz bir tabloda (`GUARDS`, 512 yuva) tutulur: tanı kodu bir kilit tutulurken de çalışabilmeli.
- Taşma sırasında: yığın koruma sayfasına inince önce sayfa hatası olur; CPU hata çerçevesini aynı (taşmış) yığına yazamayınca çift hata (#DF) olur ve IST yığınında çalışan işleyici bunu `is_guard_address(CR2 / rsp)` ile tanır: `PANIC: KERNEL YIGINI TASTI: yigin koruma sayfasina girildi (rsp=..., adres=...)`. Çekirdek kipinde koruma sayfasına doğrudan sayfa hatası da (örn. büyük yerel dizi) aynı mesajı verir.
- Test kancası: sistem çağrısı 408 (`kstack [BAYT]` aracı) çekirdek yığınında BAYT kadar (0 = taşana kadar) özyineleme yapar.

### Nasıl doğrulandı (`tests/kstack_test.py`)
- `kstack 40000` (64 KiB'lik yığının içinde kalan özyineleme) sorunsuz döndü; `kstack` (sınırsız) çekirdeği `KERNEL YIGINI TASTI` mesajıyla durdurdu (rsp koruma sayfasının son baytlarında). Öncesinde sessizce heap'in komşu belleğini bozardı.
- Negatif kontrol: Koruma sayfasının kaydı atlandığında (sayfa eşlemesi kaldırıldı ama tabloya girmedi, geri eşlenmedi) sistem açılışta bile ayağa kalkamadı: yığın heap'e dönerken eşlemesiz sayfaya erişim hata verdi. Bu, korumanın donanımda gerçekten etkin olduğunu gösterir; tanı mesajı yolu ise olumlu testle doğrulandı.
- Tüm görev yığınları yeni yoldan ayrıldığı için kernel açılış testleri ve diğer tüm uçtan uca testler dolaylı doğrulama sağlar.

### Sınırlar
- Koruma yalnızca görev (çekirdek iş parçacığı ve süreç) yığınlarında; açılış yığını (Limine'in), çift hata yığını ve `SYSCALL_KERNEL_RSP` zaten görev yığınına işaret ettiğinden ayrı değil. Yığın boyutu 64 KiB sabit, taşma durumunda sistem durur (kurtarma yok). Koruma sayfası başına 4 KiB heap kaybı (görev başına). Yığın içindeki taşmanın bir üst bellekten taşması (yığının *üstüne* yazma) tespit edilmez.

## F3. Ağ için kesme tabanlı G/Ç ve düşük gecikme

### Ne yapıldı
- virtio-net alım kesmesi: PCI yapılandırma alanındaki "kesme hattı" (0x3C) okunur (QEMU/OVMF'de atanmış IRQ), PIC'te açılır (`pic::unmask`; bağımlı PIC hatlarında ana PIC'te kademe IRQ2 de). İşleyici (`virtio_net::handle_interrupt`) kartın kesme durum yazmacını (legacy `ISR`, okununca temizlenir) okuyarak hattı bırakır, `net::on_interrupt` ile ağ iş parçacığını (`netd`) uyandırır ve EOI gönderir.
- Hattı paylaşabilen virtio-blk'nin de durum yazmacı okunur ve disk/ağ gönderim kuyrukları için aygıta "tamamlanma kesmesi gönderme" bayrağı (`VIRTQ_AVAIL_F_NO_INTERRUPT`) kurulur: yoklayarak bekleyen kuyruklar kesme üretmez; yalnızca ağ alımı keser.
- `netd` artık `sleep_unless(1, RX_PENDING)` ile uyur: kesme bir zamanlayıcı vuruşunu beklemeden uyandırır; kesme `netd` çalışırken gelirse bayrak sayesinde uyumadan bir tur daha atılır (uyandırma kaybolmaz). Kesme yoksa ya da maskeliyse eskisi gibi her vuruşta yoklar (TCP zamanlayıcıları da her turda çalışır).
- `ping` ve ARP çözümü paketleri kendileri toplamak yerine `netd`'nin işlemesini bekler (`NET_WAITERS` ile `netd` paket işleyince uyandırılır; `ping` bekleyenler listesine ÖNCE yazılıp koşul SONRA denetlendiği için kayıp uyanma yok). Böylece ölçülen süre gerçek uyandırma gecikmesini içerir.
- Mikrosaniye saati: TSC, açılıştaki 1 saniyelik zamanlayıcı beklemesi sırasında PIT'e göre kalibre edilir (`time::micros`). `ping` süreyi mikrosaniye (TSC) olarak döndürür ve `sure=0.789 ms` biçiminde yazar (eskiden 10 ms'lik vuruşla `sure<=N ms`).
- Gözlem/denetim: `ifconfig` "kesme: IRQ N (M alim kesmesi)" gösterir; yeni `netirq [on|off]` (sistem çağrısı 409) kesmeyi PIC'te açar/kapatır (kapalıyken yoklama kipi, karşılaştırma için); `netinfo` 36 bayta çıktı (IRQ numarası, kesme sayısı).

### Nasıl doğrulandı (`tests/irq_test.py`)
- `ifconfig` bir IRQ hattı gösterir; kesme açıkken `ping 10.0.2.2 10`: ortalama 0,79 ms, alım kesmesi sayacı artar. `netirq off` iken aynı ping: ortalama 9,4 ms (örnekler ~10,1 ms: paket zamanlayıcı vuruşunu bekliyor), kesme sayacı artmaz (hat maskeli). Kesme açıkken ortalama < 3 ms ve yoklamadan en az 2 kat kısa; yeniden açınca ping çalışıyor. (Ölçülen fark ~12 kat.)
- İlk sürümde ölçüm yanlıştı: `ping` gönderdikten hemen sonra kendisi `process_incoming()` çağırıyordu, QEMU yanıtı eşzamanlı kuyruğa koyduğu için iki kipte de ~0,4 ms çıktı; yani test kesmeyi değil ping'in kendi yoklamasını ölçüyordu. `ping` yalnızca `netd`'yi beklediğinde fark ortaya çıktı.
- Negatif kontrol: Kesme işleyicisinde `netd` uyandırması kapatılınca (kesmeler gelmeye devam ederken) kesme açıkken RTT 9,8 ms'ye çıktı ve iki kontrol düştü.
- Ağ testleri (`net_test`, `tcp_test`, `dhcp_test`) yeni yolla da geçer (aşağıdaki regresyon satırı).

### Sınırlar
- Yalnızca alım için kesme; gönderim hâlâ eşzamanlı yoklama (aygıt alana kadar bekler, küçük çerçevelerde µs). Disk kesmesi yok (yoklama).
- Kesme hattı atanmamışsa (0/0xFF) otomatik yoklamaya dönülür ama bu durum test edilmedi (QEMU'da hat hep atanıyor). PIC (8259) kullanılıyor; IOAPIC/MSI yok. Seviye tetiklemeli hat için ISR durum yazmacını okumak şart (okunmazsa kesme sürekli yinelenir); paylaşılan hat yalnızca bilinen iki virtio aygıtı için ele alındı.
- `netd` hâlâ tek iş parçacığı; TCP zamanlayıcı çözünürlüğü hâlâ 10 ms (RTO 1 sn+). Zaman damgası TSC'ye dayalı kalibrasyon gerçek donanımda frekans değişimlerine karşı kırılgan olabilir (QEMU'da sanal saat izlenir).
- Bulgu (tcp_test): F3 sonrası `tcp_test`teki kayıplı indirme (`netdrop 7`) takıldı. Nedeni kesme yolu değil, kayıp düğmesinin kesinlikle periyodik olmasıydı (her 7. olay): olay sırası sabitlenince (kesme açıkken paket işleme zamanlaması değişti) konak tarafındaki (QEMU slirp) yeniden gönderilen aynı segment hep düşüyor ve slirp'in üstel yeniden gönderim geri çekilmesi 300 sn'de bile bitirtmiyordu (yoklama kipinde aynı yük 39 sn sürmüştü). Kesme açıkken `netdrop 25` 9 sn, kayıpsız 0,1 sn'de bitti. Düğme sabit tohumlu sözde rastgele (xorshift, ortalama 1/N) yapıldı; sonra `tcp_test` kesme açıkken geçti. Ders: periyodik kayıp, gerçek ağları taklit etmez ve test sonucunu olay sırasına bağlı yapar.
- Regresyon: `shell_test`, `tcc_test`, `disk_test`, `signal_test`, `jobs_test`, `net_test`, `dhcp_test`, `sigh_test`, `jobctl_test`, `tools_test`, `cache_test`, `stack_test`, `kstack_test`, `irq_test` tam regresyonda geçti; `tcp_test` rastgele kayıp düzeltmesinden sonra ayrıca yeniden koşturulup geçti.

## F4. SMP başlangıcı: ikinci çekirdeği uyandırma

### Ne yapıldı
- Limine'den çok çekirdek isteği (`MpRequest`); `smp::init` (zamanlayıcı testinden sonra, kesmeler açıkken) BSP dışındaki her çekirdeğe (AP) `goto_address` yazar. AP'ler Limine'in verdiği yığında, 64 bit kipte, kesmeler kapalı çalışmaya başlar ve `ap_main`e girer: ortak bir sayaca "geldim" yazar, sonra bir "nabız" sayacını sonsuza kadar artırır.
- BSP en çok 1 sn bekler ve `smp: N cekirdek (BSP + M ek cekirdek calisiyor)` yazar. `cpuinfo` (sistem çağrısı 410) çekirdek sayısını, çalışan AP sayısını ve nabız sayacını verir; iki çağrı arasında nabız artıyorsa AP gerçekten kod çalıştırıyordur.
- Varsayılan `./run.sh` tek çekirdeklidir (`smp: 1 cekirdek (BSP + 0 ...)`); ek çekirdek için `QEMU_EXTRA="-smp 2"`.

### Nasıl doğrulandı (`tests/smp_test.py`, `-smp 2`)
- Açılış günlüğü `smp: 2 cekirdek (BSP + 1 ek cekirdek calisiyor)` der; `cpuinfo` `cekirdek=2 calisan_ap=1` gösterir; yarım saniye arayla nabız yüz binlerce artar; kabuk ve ağ (`ping`) AP çalışırken sağlam.
- Negatif kontrol: AP'leri başlatma (`goto_address.write`) atlanınca açılış satırı, `cpuinfo` ve nabız kontrolleri düştü (nabız 0 → 0).

### Sınırlar (bilinçli)
- Kapsam yalnızca "ikinci çekirdek çalışıyor"u göstermek: AP'ler kendi GDT/IDT/TSS'sini kurmaz (Limine'inkini kullanır), kesme almaz (kesmeler kapalı), scheduler'a katılmaz, hiçbir iş yapmaz. Çekirdeğin geri kalanı hâlâ tek çekirdek varsayar: `SpinLock` yalnızca kesmeleri kapatır (gerçek çok çekirdekte karşılıklı dışlama sağlamaz, bir atomik bayrak spin'i var ama kesme-güvenliği tek CPU için), çekirdek yığın/TLB boşaltma (shootdown), APIC/IPI, CPU başına veri ve yerel zamanlayıcı yok.
- Gerçek SMP için sırayla: CPU başına GDT/TSS/IDT, yerel APIC zamanlayıcı, CPU başına çalışma kuyruğu ve "geçerli görev", kilitlerin çok çekirdek güvenli denetlenmesi, TLB shootdown, PIC yerine IOAPIC.

## Aralıklı cowtest hatası (çözüldü)

- Belirti: tam regresyonda bir kez kabuk açılmadı; günlük `cowtest(cocuk): ilk=42305 sonra=42303 ...` satırında kesilmiş görünüyordu. "Donma" sanıldı.
- Yakalama: `tools/boot-hunt.py` (6-8 paralel QEMU, her işçide ayrı ESP/disk/OVMF_VARS, 90 sn içinde "RustOS kabugu" gelmezse monitörden döküm). 167 açılışta 1 takılma yakalandı. Döküm: CPU `hlt` döngüsünde, kesmeler açık, PIC/APIC normal; yani kilitlenme değil, çekirdek **panikledi** (`usertest.rs:41`, `cowtest` çıkış kodu 2). Eski gözlemde panik satırı büyük olasılıkla günlüğün kesilen kısmındaydı.
- Neden: `cowtest` adım 1'de çocuk `first - second == 1` bekler, ama `meminfo()` sistem genelinde boş çerçeve sayar. Fork'tan sonra ebeveyn de çalışır; kendi paylaşımlı (COW) yığın sayfalarına yazınca (`println`) çerçeve kopyalar. Zamanlayıcı çocuğu ölçüm penceresinde (ilk ile ikinci `meminfo` arası) keserse ebeveynin harcadığı çerçeve çocuğun sayımına girer (`first - second == 2`). Başarısız çıktıda ebeveynin satırı çocuğun `println`inin ortasına girmişti, yani ikisi aynı anda çalışıyordu.
- Düzeltme: çocuk ölçmeden önce `sleep(30)` (ebeveyn `waitpid`te bloklanmış olur). Çekirdek değişmedi; F1-F4 ile ilgisi yok, test zamanlamaya bağımlıydı.
- Doğrulama: düzeltmeden sonra aynı avcıyla 1000 açılış, 1000 başarılı, 0 takılma (öncesi 167'de 1). Kanıt dolaylı: çerçeve harcayanın ebeveyn olduğu doğrudan ölçülmedi; hata kaybolduğu için hipotez desteklendi. Sıklık düşük olduğundan "kanıtlandı" denemez, ama 1000 temiz açılışta hata tekrarlama olasılığı ~%0,25.
- Bilinen sınır: `meminfo` tabanlı çerçeve sayımı yapan başka testler de (örneğin "tum surecler bitince frame sayisi ayni") aynı türden arka plan tüketimine açıktır; şimdilik tek başarısızlık gözlendi.
