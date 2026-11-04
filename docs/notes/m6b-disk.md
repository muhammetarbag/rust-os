# M6 (ikinci yarı): kalıcı disk (virtio-blk + ext2)

## Ne yapıldı

- `src/pci.rs`: PCI yapılandırma uzayını (G/Ç portları 0xCF8/0xCFC) tarayıp aygıt bulur; G/Ç alanı ve veriyolu yöneticiliğini (DMA) açar.
- `src/blockdev.rs`: virtio-blk, eski (legacy) PCI arayüzü. Kesme kullanmaz: istek gönderilip tamamlanana kadar yoklanır. Her istek 512 baytlık sektörlerde, en çok bir sayfa; veri DMA için ayrı bir "sıçrama" sayfasından geçer.
- `src/pmm.rs`: `alloc_contiguous` (virtqueue için fiziksel olarak ardışık sayfalar).
- `src/ext2.rs`: ext2 sürücüsü. Okuma, yazma, dosya ve dizin oluşturma, silme, kısaltma. Bloklar: 12 doğrudan + tek dolaylı + çift dolaylı. Bit eşlemlerle blok ve i-node ayırma; süperblok ve grup tanımlayıcılarındaki boş sayaçlar her değişiklikte diske yazılır.
- `/data` olarak bağlanır (disk varsa). `run.sh`, `target/disk.img`'i yoksa `mke2fs` ile üretir (16 MiB, 1 KiB blok, sade özelliklerle) ve QEMU'ya `virtio-blk-pci,disable-modern=on` olarak verir. Var olan imaj korunur; sıfırlamak için dosyayı silmek yeter.
- `tests/disk_test.py`: iki açılışlı kalıcılık testi, her aşamada host'ta `e2fsck`/`debugfs`.

## Neden böyle

- Eski virtio arayüzü: G/Ç portlarıyla programlanır, MMIO eşlemesi ve PCI yetenek (capability) ayrıştırması gerektirmez; `disable-modern=on` ile QEMU yalnızca bunu gösterir. Öğrenmek ve sürücüyü küçük tutmak için yeterli.
- Yoklama (polling): Kesme işleyicisi, bekleme kuyruğu ve DMA tamamlanma bildirimi gerektirmez. Bedeli, bir disk isteği sürerken kesmelerin kapalı olması (spinlock). 16 MiB'lik bir test diskinde milisaniyeler; yüksek verimli bir sürücüde yanlış tercih olurdu.
- Write-through: Her blok değişikliği anında diske gider (yeniden başlatma ya da çökmede tutarlılık sorunu çok az; kod basit). Başlangıçta önbellek yoktu; okuma önbelleği sonradan eklendi (m19), yazma hâlâ write-through.
- Bilinmeyen özellikli imajı reddetme: Süperbloktaki `incompat` ve `ro_compat` bayraklarında yalnızca `filetype`, `sparse_super` ve `large_file` kabul edilir. Dizin dizini (`dir_index`), uzantılar (`extents`), günlük (`journal`) gibi özellikleri yazmayı bilmeden bağlamak diski bozardı.
- Tüm yeni bloklar sıfırlanır: Dolaylı tablolar ve veri blokları ayrılırken sıfırlanır; böylece kısmi yazma her zaman oku-değiştir-yaz yapabilir ve delikler (yazılmamış aralıklar) sıfır olarak okunur.

## Nasıl doğrulandı

- Birinci açılış (temiz disk): `mke2fs`'in yazdığı `README.txt` OS'tan okundu; `/data/proje` oluşturuldu, içine `>` ve `>>` ile yazıldı; `/bin/tcc` (434 528 bayt, çift dolaylı blokları kullanır) diske kopyalandı ve `wc` aynı boyutu verdi. Ardından host'ta: `e2fsck -fn` temiz; `debugfs cat` ile dosya içeriği doğru; `debugfs` ile çıkarılan kopya, orijinal `tcc` ile bayt bayt aynı.
- İkinci açılış (aynı imaj): veri kalıcı (`cat`, `wc`); dosya, boş olmayan dizin (`ENOTEMPTY`), sonra boşaltılıp dizin silindi; silinen yer yeniden ayrılıp yine silindi. Host'ta `e2fsck -fn` yine temiz.
- `e2fsck`'nin gerçekten hata yakalayabildiği, bir imaj kopyasında bilerek bir i-node'un bağ sayısı bozularak gösterildi (çıkış kodu 4, sağlam imajda 0). Süperbloktaki toplam boş blok sayısını bozmak bunu göstermedi, çünkü `e2fsck` o sayacı kendisi yeniden hesaplıyor.
- Önceki testler (`shell_test.py` 23/23, `tcc_test.py` 13/13) regresyonsuz geçti.

## Bilinen sınırlar

- Günlük (journal) yok, yani ext3/ext4 değil; elektrik kesilirse ya da QEMU çökerse çok blokluk işlemler (ör. yeni dosya = i-node + bit eşlem + dizin) yarıda kalabilir. Write-through bunu azaltır, ortadan kaldırmaz.
- Üçlü dolaylı bloklar okunmuyor/yazılmıyor (`EFBIG`): 1 KiB bloklarda dosya üst sınırı yaklaşık 64 MiB.
- Dizinler doğrusal taranır; çok girişli dizinlerde yavaş. Dizin küçülmez (boş bloklar geri verilmez).
- Sahiplik/izin değiştirilemiyor, sembolik/sert bağ yok (zaman damgaları, `rename` ve `ftruncate` sonradan eklendi: m18).
- Tek disk, tek bölüm, 4 KiB'den büyük blok yok, aygıt kesmesi yok.
