# Depolama cilası: ortak sanal kuyruk ve ext2 blok önbelleği

## Ne yapıldı

- `src/virtqueue.rs` (yeni): Eski (legacy) virtio-pci sanal kuyruğunun tek uygulaması (`Queue::new/set_descriptor/push/pop_used`, ortak yazmaç ve durum sabitleri). `blockdev.rs` (virtio-blk) ve `virtio_net.rs` (virtio-net) kendi kopyalarını sildi, ikisi de bunu kullanıyor. İki sürücüde de davranış aynı (kuyruk düzeni, yoklama, kesmesiz).
- `blockdev.rs`: aygıta giden okuma/yazma isteği sayaçları (`request_counts`, `reset_request_counts`).
- `ext2.rs`: blok önbelleği. Yazma-geçişli (write-through), LRU (en eski kullanım damgası atılır), en çok 1 MiB (1 KiB blokta 1024 blok). `read_block` önce önbelleğe bakar; `write_block` önce diske yazar sonra önbelleği günceller, yani disk her an tutarlıdır. Ek olarak süperbloğun ilk sektörünün bellekteki kopyası tutulur: boş sayaçlar her ayırma/bırakmada diskten yeniden okunmadan güncellenir (eskiden her blok ayrılışında bir okuma + bir yazma vardı).
- `diskstat` (sistem çağrısı 407, bu OS'a özgü, ve aracı): disk okuma/yazma isteği sayıları, önbellek isabet/ıskalama sayıları; komutlar `reset`, `off`, `on`, `clear`. Ölçüm ve test içindir (önbelleği kapatıp açarak aynı iş yükünün farkı gösterilir).
- `tests/cache_test.py`.

## Neden böyle

- Yazma-geçişli: Önbellek yalnızca okumayı hızlandırır. Disk her işlemden sonra güncel kaldığı için kapanışta kayıp yok, `e2fsck`/`debugfs` ana makinede her an tutarlı görür, günlük (journal) gerekmez. Yazma önbelleği (geri yazma) kod ve çökme tutarlılığı bedeli getirirdi; iş yükü okuma ağırlıklı.
- Dolaylı tablolar, dizin blokları, bit eşlemler, i-node tablosu aynı yoldan (`read_block`) geçtiği için hepsi önbellekten yararlanıyor. `read_data` her blok için dolaylı tabloyu yeniden okuyordu; önbellek olmadan bu, dosya okumasını blok başına en az iki disk isteğine çıkarıyordu.
- Önbellek kapalıyken de yazmada eski kopya atılır: Kapalı → yaz → aç sırasında bayat veri görünmesin. Süperbloğun doğrudan yazılan sektörü içeren blok da önbellekten düşürülür.
- Aygıta giden istek sayısını `blockdev` sayar (önbellekle ölçülen etki, ext2'nin kendi isabet sayacından bağımsız bir doğrulama).
- Ortak sanal kuyruk: iki sürücüde aynı ~70 satırlık kuyruk kodu vardı; yalnızca aygıta özgü kısımlar (istek başlığı, paket başlığı) kaldı.

## Nasıl doğrulandı (`tests/cache_test.py`, ayrıca `net_test`/`tcp_test`/`dhcp_test` ağ sürücüsü için)

- Aynı iş yükü (434 528 baytlık `/data/big`'i üç kez `sum`/`cat` ile, `/data` dizinini üç kez `ls -l` ile okuma) önbellek kapalıyken 5121 disk okuma isteği yaptı, açıkken 431 (12 kat az; ilk geçişte 431 ıskalama, sonrası isabet: 4690 isabet). İş yükünde yazma yok (0 yazma isteği). Çıktılar iki durumda da aynı (`sum` değerleri ana makinedeki dosyayla eşleşiyor).
- Tutarlılık: 434 KiB'lık dosyayı kopyala → `echo kisa >` ile kısalt → `cp /bin/sh` ile serbest kalan blokları yeniden kullan → `truncate` ile kısalt/uzat (ilk 100 bayt asıl, kalanı sıfır) → sil → yeni küçük dosya: her adımda `sum` doğru. Önbellekte iken `diskstat off` ile yazma, `on` sonrası okuma yeni veriyi gösterir. Dizin işlemleri (`mkdir`, dizinler arası `mv`, dizin taşıma) sonrası listeler doğru.
- Ana makinede (QEMU kapandıktan sonra): `e2fsck -fn` temiz; `debugfs cat` ile `/big` bayt bayt aynı, değişen ve taşınan dosyaların içeriği diskte doğru.
- Negatif kontrol: `write_block`ta önbellek güncellemesi bilerek kapatılınca (bayat veri) testin çok sayıda adımı (`sum`, `ls -l`, `cat`) ve ana makine kontrolleri düştü; kod geri yüklendi.
- Test yazarken bir test hatası düzeltildi: `echo yeni >` 5 bayt yazar (satır sonu dahil), 4 beklenmişti.
- Regresyon: `shell_test`, `tcc_test`, `disk_test`, `signal_test`, `jobs_test`, `net_test`, `tcp_test`, `dhcp_test`, `sigh_test`, `jobctl_test`, `tools_test`, `cache_test` ve kernel açılış testleri sırayla koşturuldu, hepsi geçti (çıkış kodu 0). Ağ testleri `virtio_net`in ortak kuyruğa geçişini, `disk_test`/`tools_test` ise `blockdev`in geçişini ve önbelleği kapsar.

## Bilinen sınırlar

- Yalnızca okuma için ve yalnızca bloklar önbelleklenir (dizin girişi/i-node ayrıştırma sonuçları önbelleklenmez); `read_data` hâlâ her blok için `read_inode`, `map_block` yapar, yani önbellek isabetleri bile bellek kopyası maliyeti taşır. Sıralı okumada ileriye okuma (read-ahead) ve bitişik blokları tek istekte toplama yok (disk başına istek hâlâ blok başına).
- Önbellek boyutu sabit (1 MiB), bellek baskısına göre küçülmez. LRU en eskiyi aramak O(n) (n ≤ 4096).
- Yazma önbelleği yok: Çok yazma yapan iş yüklerinde sayaç değişmez (`disk_yazma` hep blok başına). `fsync` hâlâ bir şey yapmaz çünkü yazmalar zaten diskte.
- Önbellek ve `diskstat` komutları tek ext2 bağlaması için global (iki ext2 diski bağlamak ayrı önbellek istemez).
- Sanal kuyruk modülü hâlâ eski (legacy) arayüze ve G/Ç port yazmaçlarına özgü; modern virtio-pci (MMIO/PCI yetenekleri) için ayrı sürücü gerekir. Kuyruk derinliği/çok tanımlayıcılı eşzamanlı istek yok (disk her seferinde bir istek).
