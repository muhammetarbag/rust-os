# M1: seri port ve println!

## Ne yapıldı

- `src/serial.rs`: 16550 UART sürücüsü (COM1, port `0x3F8`), `print!`/`println!` makroları.
- `src/sync.rs`: `AtomicBool` tabanlı basit spinlock.
- `src/main.rs`: `_start` seriyi başlatıp yazı basıyor; panic handler konum ve mesajı seriye yazıyor.

## Neden böyle

- Seri port: Ekran sürücüsü yazmadan kernel'den dışarıya çıktı almanın en ucuz yolu. QEMU'da `-serial stdio` ile doğrudan terminale düşer. Sonraki tüm debug işleri buna dayanacak.
- Port I/O: x86'da bazı aygıtlar bellek yerine ayrı bir "port" adres uzayında durur ve `in`/`out` komutlarıyla konuşulur. Rust'ta bunun için satır içi assembly (`asm!`) kullandık, çünkü derleyicinin böyle bir komutu yok.
- Başlatma sırası (`init`): kesmeleri kapat, bölücüyü ayarlamak için DLAB bitini aç, bölücüyü 1 yap (115200 baud), DLAB'ı kapatıp 8N1 formatını seç, FIFO'yu aç. QEMU bunlara bakmadan da çalışır, ama gerçek donanım ve doğru davranış için yapılır.
- Yazmadan önce `Line Status` yazmacının (taban+5) bit 5'ine bakıyoruz: "gönderici hazır" olana kadar bekle. Aksi halde hızlı yazınca bayt kaybolabilir.
- Spinlock: Şimdilik tek çekirdek ve kesmeler açık değil, ama `println!` ilerde kesme işleyicilerinden de çağrılacak. Kilidi baştan koymak, o zaman yarış durumlarını önler.
- `force_unlock`: Kilit tutulurken panic olursa (örneğin `write_fmt` içinde) panic handler'ın `println!`'i sonsuza kadar kilitte beklerdi. Panic'ten sonra kod bir daha normal çalışmayacağı için kilidi zorla açıyoruz.

## Nasıl doğrulandı

- `./run.sh` ile çalıştırıldı: `merhaba kernel` ve biçimlendirilmiş sayılar (`1 + 1 = 2, 255 = 0xff`) basıldı.
- Geçici olarak `panic!` eklenip denendi: `PANIC: panicked at src/main.rs:14:5:` ve mesaj basıldı. Sonra kaldırıldı.

## Dikkat

- Seri port için `\r\n` dönüşümü yapmadık, QEMU `-serial stdio` bunu sorun etmiyor. Gerçek bir terminalde (minicom vb.) satırlar kayabilir.
- Spinlock kesmelerle kullanılırsa, kilidi tutan kod kesme işleyicisi tarafından bölünüp aynı kilidi isterse kilitlenme olur. M2'de kesme açılırken bu iş çözülecek (kilit tutulurken kesmeleri kapatma).
