# Disk kesmesi ve geri yazma (H5)

## 1. kısım: kesmeyle disk G/Ç

### Ne yapıldı

- `sync::Mutex` (uyuyabilen kilit): tutulurken kesmeler açık kalır, kilit doluysa çağıran uyur (`WaitQueue::wait_until_uninterruptible`). `ext2` durumu ve `FileHandle` dosya ofseti artık bununla korunur;
  eskiden `SpinLock` (kesmeler kapalı) disk G/Ç'si boyunca tutuluyordu, yani bekleyen görev ne uyuyabiliyor ne de kesme alabiliyordu. `blockdev::DEVICE` de `Mutex`.
- `blockdev` (virtio-blk): istek gönderildikten sonra görev `sleep_unless(1 vuruş, kuyrukta tamamlanma var mı)` ile uyur; disk kesmesi (`handle_interrupt`: ISR durum yazmacını okuyarak hattı bırakır, uyuyanı `wake_sleeping` ile uyandırır)
  görevi hemen çalıştırır. Kesme kaçsa bile en geç bir vuruş (10 ms) sonra yoklama yakalar. Kesmelerin kapalı olduğu erken açılışta (ext2 bağlama) eski gibi doğrudan yoklanır. Zaman aşımı 30 sn.
  Disk ve ağ kartı bu QEMU yapılandırmasında aynı IRQ hattını paylaşıyor; ağ işleyicisi `blockdev::handle_interrupt`i de çağırır, ayrı bir disk kolu da vardır.
- Zamanlayıcı: boşta görev `hlt`den uyanınca hemen `schedule()` çağırır; zamanlayıcı dışı bir kesme bir görev uyandırdıysa (`NEED_RESCHED`) kesmeden çıkarken hemen yeniden zamanlanır (`preempt_after_irq`). Eskiden uyanan görev bir
  sonraki 10 ms'lik zamanlayıcı vuruşunu beklerdi (disk için istek başına ≥ 10 ms; ağ ve klavye için de gecikme).
- Kullanıcı `println!`i artık satırı yığın tamponunda toplayıp TEK `write` ile yazar (kabuğun `[1] 37` satırı, çocuğun çıktısıyla parça parça karışıyordu).
- Gözlem araçları: `diskstat` ikinci satırda `disk_kesme=N` yazar (sistem çağrısı 413); `diskstat poll` disk beklemesini eski meşgul bekleyişe zorlar, `diskstat irq` geri döner (test düğmesi); `iowork` aracı (çocuk diske yazarken ebeveynin aldığı CPU payı).

### Nasıl doğrulandı (`tests/diskirq_test.py`)

- Her disk isteği için bir kesme: 2670 istek, 2670 kesme.
- `iowork`: çocuk diske yazarken ebeveyn CPU'nun kesme kipinde %77'sini, yoklama kipinde %12'sini alır (yoklama kipi eski sürücünün davranışı: bekleyen görev CPU'yu yer). Test eşikleri: ≥ %55, ≤ %40, oran ≥ 2.
- Yazılan veri doğru (`sum`), ana makinede `e2fsck` temiz. Regresyon 22/22.
- Negatif kontrol: her zaman yoklama (`if false`) yakalandı. PIC'te disk hattını açma satırını kaldırmak fark yaratmadı: hat ağ kartıyla paylaşıldığı ve ağ tarafından açıldığı için satır bu yapılandırmada gereksiz.

### Maliyet

Kesmeli G/Ç, QEMU'nun (TCG) tamamlanma gecikmesini görünür kılar: istek başına ≈ 1,5 ms (yoklamalı sürücü bu süreyi meşgul beklerdi ama sistemi de kilitlerdi). G/Ç ağırlıklı testler yavaşladı
(`disk_test` 22 → 35 sn, `cache_test` 14 → 18-30 sn); geri yazma gelince (2. kısım) bu süreler eski değerin altına indi (`disk_test` 15 sn, `cache_test` 9 sn). Çözüm istek sayısını azaltmaktı: bitişik blokları tek istekte birleştirmek ve yazmaları geri yazma önbelleğinde toplamak (2. kısım).

### Bu işin ortaya çıkardığı test yarışları (zamanlama değişince görünür oldu, kodda değil testlerde düzeltildi)

- `jobctl_test`: `ticker 200 &` çıktısındaki `[4] 37` satırı çocuğun çıktısıyla bölünüyordu (→ `println!` tek `write`); `kill -9` sonrası "Bitti" bildirimi bazen `kill` komutunun kendi çıktısında, bazen sonraki istemde çıkar.
- `jobs_test`: `cat &` bildirimi ve `echo a & echo b`nin arka plan çıktısı istemden önce ya da sonra gelebilir; test ikisini de kabul eder.
- `harness.py`: test istisnayla bitince QEMU arkada kalıyor ve disk kilidini tutarak sonraki testleri kilitliyordu; `atexit` ile temizleniyor.

### Bilinen sınırlar

- Tek istek uçuşta (tek tanımlayıcı zinciri ve tek sıçrama sayfası); sırayla, birleştirme ve kuyruk derinliği yok. Disk ve ağ IRQ hattı paylaşımı QEMU/q35 yönlendirmesine bağlı.
- Mutex'te öncelik tersine çevrilmesi, adil sıra ve sahiplik denetimi yok; yalnızca görev bağlamında kullanılır.

## 2. kısım: geri yazma önbelleği, fsync / sync, boşaltıcı

### Ne yapıldı

- ext2 blok önbelleği artık GERİ YAZMALI (write-back): `write_block` yalnızca önbellekte "kirli" (`CachedBlock.dirty`) işaretler; disk yazması şu anlarda olur:
  `fsync` / `syncfs` / `sync` sistem çağrıları (Linux numaraları 74/75, 306, 162), temiz kapanış (`vfs::sync_all()` QEMU'yu kapatmadan önce), arka plan boşaltıcısı
  (kernel iş parçacığı `vfs::start_flusher`: ilk kirlenmeden `DIRTY_EXPIRE` = 10 sn sonra her şeyi yazar), önbellekten atılma (dolu önbellekte en eski blok kirliyse önce yazılır),
  önbellek kapatma/boşaltma (`diskstat off|clear` önce `sync` eder).
- `flush_dirty`: kirli blokları blok numarasına göre sıralı alır, BİTİŞİK olanları tek istekte birleştirir (en çok bir aygıt sayfası = 4 blok) ve temiz işaretler. Süperblok sayaçları (boş blok / i-node) da bellekte
  tutulur (`superblock_dirty`) ve `sync`te yazılır; eskiden her blok ayırmada süperblok sektörü diske yazılıyordu.
- `Filesystem::sync` (varsayılan boş) ve `Handle::sync`; `sync` aracı, `diskstat wthrough|wback|sync` (yazma-geçişli kip / geri yazmalı kip / şimdi yaz) ve `kirli_blok=N` sayacı (sistem çağrısı 414).

### Nasıl doğrulandı (`tests/writeback_test.py`, ana makinede `debugfs` / `e2fsck`)

"Elektrik kesintisi" = QEMU'ya SIGKILL (guest'in tamamlanmış yazmaları ana makine önbelleğinde kalır, guest önbelleğindeki kirli bloklar kaybolur):
- A: `sync`siz güç kesilirse dosya diskte YOK, disk yine de tutarlı (e2fsck temiz: hiçbir şey yarım yazılmamış).
- B: `sync` sonrası güç kesilirse dosya diskte VAR (içerik birebir), kirli blok sayısı 0, e2fsck temiz.
- C: hiçbir şey yapılmazsa 7 sn sonra veri hâlâ kirli, 14 sn sonra boşaltıcı yazmış (kirli blok 0); güç kesilince dosya VAR.
- D: temiz kapanış (`exit`) bekleyen yazmaları diske iter; e2fsck temiz.
- E: aynı 434 KB'lık kopyalama geri yazmada 111, yazma-geçişlide 2664 disk yazma isteği yapar (24 kat az: bitişik bloklar birleşir, bit eşlem ve süperblok güncellemeleri toplanır); 3 MiB'lik dosya (önbelleği aşar,
  kirli bloklar atılırken yazılır) `sync` + önbellek boşaltma sonrası diskten doğru okunur (`sum`), e2fsck temiz.
- Negatif kontroller (kod bilerek bozuldu): kapanışta sync yok, boşaltıcı yok, `fsync` boş, atılan kirli bloğun yazılmaması — dördü de yakalandı (D adımı kapanış senkronunu, C boşaltıcıyı, B `fsync`i, E atılan kirli bloğun yazılmasını ölçer).

### Bilinen sınırlar

- Günlük (journal) yok: geri yazma kipinde güç kesintisi `sync` ortasında olursa (bitmap yazıldı, i-node yazılmadı) ext2 tutarsız kalabilir (gerçek ext2 de öyle; `e2fsck` onarır). Yazma sırası blok numarasıdır (süperblok/bitmap/i-node tablosu verilerden önce),
  bağımlılık sıralaması yok. `fsync(fd)` yalnızca o dosyayı değil bütün dosya sistemini yazar (`sync` ile aynı).
- Arka plan boşaltıcısı tek eşik (10 sn) kullanır; Linux'un dirty ratio / writeback throttling'i yok. Kirli veri çok birikirse önbellek 1 MiB'tir: atılan kirli blok zaten yazılır, yani tavan vardır.
- `disk_okuma` tarafında okuma birleştirme / ileri okuma (read-ahead) yok; yalnızca yazma birleştirilir.
- Süperblok `s_wtime`/`s_state` güncellenmez; "temiz kapanış" bayrağı yok (e2fsck bunu zorunlu görmüyor).
