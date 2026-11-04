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
