# Ekran konsolu (framebuffer)

## Ne yapıldı

- `src/fbcon.rs`: Limine'in kurduğu grafik çerçeve tamponunda metin konsolu. 8x8 bit eşlemli font (`font8x8` crate'i, no_std), 2 kat büyütülmüş (16x16 hücre), 1024x768'de 64 sütun x 48 satır. `\n`, `\r`, `\t`, geri silme (`\x08`) ve taşınca yukarı kaydırma var; imleç ve renk kaçış dizileri yok.
- `serial::_print` artık her çıktıyı hem seri porta hem ekrana yazıyor. Böylece açılış günlüğü, kabuk ve TTY yankısı (echo) ekranda görünüyor; PS/2 klavyeden yazılan tuşlar kabuğa ulaşıyor.
- `limine.conf`: `resolution: 1024x768`.
- `tools/screenshot.py`: OS'u başlatıp QEMU monitöründen tuş gönderen ve `screendump` ile `target/screen.png` üreten araç (yalnızca standart kütüphane).

## Neden böyle

- Her satırı çizen basit bir yaklaşım: Her hücreyi doğrudan çerçeve tamponuna piksel piksel yazıyoruz (volatile). Yavaş ama QEMU'da sorun değil, kod kısa.
- Kaydırma, çerçeve tamponu belleğini `copy` ile yukarı taşır. Gerçek donanımda video belleğinden okumak çok yavaş olurdu; orada bir arka tampon (ayna) kullanılmalı.
- `fbcon`'un kilidi `SERIAL` kilidinin içinde alınır (hiçbir yerde ters sırada alınmaz), panic işleyicisi ikisini de zorla açar.
- Türkçe karakterler: font yalnızca ASCII. UTF-8 çok baytlı karakterler ekranda atlanır (seri çıktı etkilenmez); bu yüzden kernel mesajlarında Türkçe harf kullanmıyoruz.

## Nasıl doğrulandı

- `tools/screenshot.py` ile: açılış günlüğü (kernel testleri), kabuk istemi, PS/2 klavyesiyle (QEMU monitörü `sendkey`) yazılan `echo ekran!` ve `ls /bin` komutları ve çıktıları ekranda doğru çizildi; satırlar uzun olunca sarıyor, sayfa dolunca yukarı kayıyor.
- `shell_test.py` (23/23), `tcc_test.py` (13/13) ve `disk_test.py` regresyonsuz geçti (eklenen ekran çıktısı seri çıktıyı değiştirmiyor).

## Bilinen sınırlar

- İmleç, renkler, ANSI kaçış dizileri, geri kaydırma (scrollback) yok.
- Yalnızca 32 bit/piksel çerçeve tamponu.
- Her yazıda `SCALE x SCALE` piksel tek tek çiziliyor; çok yazı basılırsa yavaşlar (açılış testlerinin süresine etkisi gözlenmedi).
