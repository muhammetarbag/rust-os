# M3: bellek yönetimi

## Ne yapıldı

- `src/boot.rs`: Limine'a üç şey soruyoruz: HHDM ofseti, bellek haritası ve 256 KiB kernel yığını. Request'ler `.limine_requests` bölümünde, başlangıç ve bitiş işaretçileri arasında durur (`linker.ld`'de `KEEP` ile).
- `src/pmm.rs`: Fiziksel çerçeve (frame) allocator'ı. Bit eşlem: bit 1 = kullanımda, 0 = boş.
- `src/vmm.rs`: 4 seviyeli sayfa tablolarını yürüyüp `map`, `unmap`, `translate` yapar.
- `src/heap.rs`: Kernel heap. Adrese göre sıralı, komşularıyla birleşen bağlı liste allocator'ı; `#[global_allocator]`.
- `src/memtest.rs`: Açılışta çalışan kendi kendine testler (başarısızlık = panic).

## Neden böyle

- HHDM (higher half direct map): Limine, tüm fiziksel belleği `0xffff800000000000 + fiziksel adres` sanal adresine eşler. Sayfa tabloları fiziksel adreslerle çalışır ama kod sanal adres kullanır; HHDM sayesinde herhangi bir fiziksel adrese (sayfa tablosu, bit eşlem) kod içinden erişebiliyoruz.
- Neden `limine 0.5.0`: Son sürüm (0.6.5) `#![feature(ptr_metadata)]` kullandığı için stable'da derlenmiyor (doğruladık). 0.5.0 stable'da derleniyor ve ihtiyacımız olan request'leri içeriyor.
- Bit eşlem: Basit, hata ayıklaması kolay. 4 KiB'lık her çerçeve için 1 bit demek, 1 GiB bellek için 32 KiB. Bit eşlemin kendisi, ilk yeterince büyük USABLE bölgenin başına konur ve kullanımda işaretlenir. Sadece USABLE bölgeler boş sayılır. Bootloader'ın "reclaimable" bölgeleri, bellek haritası cevabı ve Limine'in sayfa tabloları orada olduğu için şimdilik dokunulmaz.
- Sayfa tabloları: Her seviye 512 girişli (9 bit indeks). Eksik ara tablo gerekirse PMM'den bir çerçeve alınıp HHDM üzerinden sıfırlanır. Limine'in 2 MiB/1 GiB'lik büyük sayfaları için `translate` desteği var; `map` ise yolunda büyük sayfa görürse hata verir.
- NX biti: EFER.NXE açık değilse sayfa girişindeki 63. biti set etmek hataya yol açar. `vmm::init` bunu bir kez okur; test sonucunda `nx=true`.
- Heap sanal adresi: `0xffffa00000000000`, yani Limine'in kullanmadığı bir PML4 girişi. Orada büyük sayfa çakışması olmaz.
- Allocator: Boş bloklar bağlı listede adrese göre sıralı tutulur. Serbest bırakınca hem önceki hem sonraki blokla birleştirilir; böylece parçalanma geri alınır. Bloklar en az `FreeBlock` başlığı kadar (16 bayt) olmalı; parçalanma sonucu bundan küçük artık kalacaksa o blok kullanılmaz.

## Nasıl doğrulandı (QEMU'da)

- `[ok] pmm`: 256 çerçeve alındı, hepsi farklı ve sayfa hizalı; sayaç doğru azaldı; hepsi bırakılınca sayaç başa döndü.
- `[ok] vmm`: Eşlenmemiş adresin `translate` sonucu `None`; `map` sonrası doğru fiziksel adres; sanal adrese yazılan değer HHDM takma adından okundu (aynı çerçeve iki sanal adreste); ikinci `map` hata verdi; `unmap` çerçeveyi döndürdü; sonra `translate` `None`.
- `[ok] heap`: `Box`, 10000 elemanlı `Vec`, `String`/`format!`, 4096 hizalı tip, 40000 tahsis/serbest bırakma; sonunda boş bayt ve blok sayısı başlangıçla aynı (sızıntı ve parçalanma yok).
- Negatif kontrol: Sonraki blokla birleştirmeyi geçici olarak kapatınca test `memtest.rs`'de başarısız oldu; geri alınca geçti.

## Bilinen sınırlar

- Heap sabit 2 MiB; büyümüyor. Büyük bir ihtiyaç çıkarsa `heap::init` mantığı genişletilmeli.
- `unmap` ara tabloları serbest bırakmıyor.
- Bellek haritasındaki bootloader-reclaimable bölgeler geri kazanılmıyor.
- Kernel hâlâ Limine'in ayırdığı yığında çalışıyor; guard page yok.
- Tek çekirdek varsayımı; PMM ve heap kilitleri kesmelere karşı korur, çok çekirdeğe karşı test edilmedi.
