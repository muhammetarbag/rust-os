# TCP ve ilk ağ uygulamaları

## Ne yapıldı

- `src/tcp.rs` (yeni): TCP durum makinesi ve `SOCK_STREAM` soketleri.
  - Üçlü el sıkışma (aktif ve pasif açılış), MSS seçeneği (gönderilir, alınır), sıra numaraları 32 bitte sarmalı karşılaştırılır.
  - Veri: gönderim tamponu (64 KiB, `snd_una`'dan başlar; uçuştakiler dahil), alım tamponu (32 KiB), MSS 1460, karşı tarafın penceresiyle sınırlı gönderim; kümülatif ACK.
  - Yeniden gönderim: tek zamanlayıcı, süre dolunca `snd_nxt = snd_una` (go-back-N), RTO 1 sn'den 8 sn'ye ikiye katlanır, 6 denemeden sonra `ETIMEDOUT`. Ayrıca 3 yinelenen ACK'te hızlı yeniden gönderim.
  - Pencere: alıcı penceresi MSS'den küçük boşluklar için 0 bildirilir (aptal pencere sendromu); `read` pencereyi açınca güncelleme ACK'i gider. Sıfır pencerede 1 baytlık yoklama (deneme sayılmaz).
  - Kapanış: FIN/FIN-ACK yolları (FinWait1/2, CloseWait, Closing, LastAck), TIME_WAIT (1 sn), RST (kapalı porta `ECONNREFUSED`, okunmamış veriyle `close` RST gönderir, Linux gibi).
  - Dinleyici: `listen` (kuyruk en çok 16), SYN kuyruğu + kabul kuyruğu toplamı sınırlı; TIME_WAIT'teki bağlantıya yeni SYN gelirse yenisi açılır.
- `net.rs`: IPv4 protokol 6 → `tcp::handle_segment`, `netd` her vuruşta `tcp::tick()`; `send_ip` ve `checksum` `pub(crate)`.
- `files.rs`: `Handle`'a `connect`, `listen`, `accept`, `shutdown` (varsayılan `ENOTSOCK`).
- `sysnet.rs`/`linux.rs`: Linux numaralı `connect` 42, `accept` 43 / `accept4` 288, `shutdown` 48, `listen` 50, `setsockopt` 54 (hiçbir şey yapmaz, 0 döner); `sendto` adres boşsa `write`'a, `recvfrom` bağlı soketlerde `read`'e eşlenir. Yeni errno'lar: `ECONNRESET`, `EISCONN`, `ENOTCONN`, `ECONNREFUSED`.
- Bu OS'a özgü `netdrop` (406): TCP segmentlerinin (gelen ve giden) ortalama 1/N'ini düşürür (başta kesinlikle her N. segmentti; m20'de sözde rastgeleye çevrildi, bkz. orada) ve yeniden gönderim/düşürülen sayaçlarını verir. Yeniden gönderim koduna gerçek bir kayıp ortamı sağlamak için (QEMU kullanıcı modu ağı hiç paket kaybetmez).
- Programlar: `nc A.B.C.D PORT` (stdin→soket, soket→stdout; poll olmadığı için `fork` ile iki süreç), `wget http://IP[:PORT]/yol [DOSYA]` (HTTP/1.0, Content-Length denetimi), `httpd PORT [KÖK]` (dosya sunar, bağlantıları sırayla işler, `/__cik` ile kapanır), `sum [-y] [DOSYA]` (bayt sayısı ve toplamı; `-y` yavaş okur), `netdrop [N]`.
- `tests/tcp_test.py`.

## Neden böyle

- Segmentler kilit altında üretilip kilit bırakıldıktan sonra gönderilir: `send_ip` ARP için uyuyabilir, uyurken spinlock tutmak kilitlenme demek. `CONNS`/`LISTENERS` tablo kilitleri hiçbir zaman bir `tcb` kilidi tutarken alınmaz; uyandırma da hep kilit dışında.
- `Drop` ağ gönderimi yapmaz (süreç çıkış yolunda kesmeler kapalı olabilir); yalnızca bayrak kurar, FIN/RST'yi `netd`'nin `tick()`'i gönderir. Kapatılan bağlantıların temizliği de orada.
- `snd_max`: Zaman aşımında `snd_nxt` geri sarılınca, ilk gönderimden gelen geç ACK'ler `snd_nxt`'in ilerisini gösterir. Bunları "göndermediğimiz şeyi onaylıyor" diye atmamak için üst sınır `snd_max`.
- Sırasız segmentler tamponlanmaz, atılır ve yinelenen ACK gönderilir. Basit; tek kayıpta pencerenin kalanı yeniden gider, ama doğruluğu bozmaz.
- TIME_WAIT atlanmadı (tasarım taslağında "atla" yazıyordu): sondaki ACK kaybolursa karşı tarafın yeniden gönderdiği FIN'e RST yerine ACK dönülebilsin diye 1 sn tutuluyor (RFC'deki 2·MSL değil, kısaltılmış).
- `nc` için iki süreç: `poll`/`select` yok; bloklayan G/Ç ile iki yönü aynı anda yürütmenin tek yolu bu.
- `httpd` isteğin başlık sonuna kadar okur: okunmamış veri varken `close` RST gönderdiği için yanıtın yarısı kesilirdi.

## Nasıl doğrulandı (`tests/tcp_test.py`, gerçek karşı taraflarla)

Ana makinede Python HTTP/yankı/yutucu sunucuları, guest'e `hostfwd=tcp` ile erişim. Hepsi geçti (son koşu: "hepsi gecti"):

- Guest → ana makine: `wget` ile 100 000 baytlık rastgele dosya indirildi, `sum` ile bayt sayısı ve toplam ana makinedekiyle aynı (dosyaya yazarak ve boruyla `| sum`); 404 yanıtı raporlandı; dinleyicisi olmayan porta `nc` → `baglanti kurulamadi (-111)` (ECONNREFUSED); `echo ... | nc` yankı sunucusunda gidiş-dönüş, sunucu FIN'i gördü.
- Yükleme: `cat` → `nc` ile 100 KB ve 434 528 baytlık `/bin/tcc` ana makineye bayt bayt aynı ulaştı.
- Pencere yönetimi: `wget | sum -y` (256 baytta bir 10 ms uyuyan okuyucu) 100 KB'ı doğru aldı; 4 KB alım tamponlu ve 4 sn geç okuyan ana makineye 434 528 bayt yüklendi (gönderim penceresi kapandı ve açıldı).
- Ana makine → guest: guest'te `httpd 8080 &`, ana makineden port yönlendirmeyle `/bin/tcc` (434 528 bayt) indirildi ve orijinalle karşılaştırıldı (aynı), `/yok` 404, `..` içeren yol 400, ardışık bağlantılar, `/__cik` ile kapanış.
- Paket kaybı (`netdrop 7`): kayıplı indirme doğru, 585 segment düştü ve kayıplı yüklemede 152 yeniden gönderim yapılarak 100 KB eksiksiz geldi; `netdrop 9` iken `httpd`'den 434 528 bayt yine bire bir geldi.
- Negatif kontrol: Yeniden gönderim (zaman aşımı geri sarması ve hızlı yeniden gönderim) geçici kapatılınca kayıplı yükleme adımı takıldı ve test zaman aşımıyla düştü; kod geri yüklendi.
- Test yazarken iki düzeltme: (1) İndirmede düşen segmentlerin yeniden gönderimini karşı taraf yapar, bu yüzden bizim sayacımız artmaz; yeniden gönderim beklentisi yüklemeye taşındı. (2) `httpd` arka planda satır yazarken istem satırı bölünebiliyor (`sh:httpd: ...\n/$`) ve harness'in istem düzenli ifadesi eşleşmiyor; komut ham gönderilip dinleme satırı beklenir, istem boş satırla alınır (aralıklı bir test kararsızlığıydı, kernel hatası değil).
- `shell_test`, `tcc_test`, `disk_test`, `signal_test`, `jobs_test`, `net_test` ve kernel açılış testleri regresyonsuz geçti (hepsi çıkış kodu 0).

## Bilinen sınırlar

- Tıkanıklık denetimi yok (yavaş başlangıç, AIMD): gönderen karşı tarafın penceresi kadar patlamayla gönderir. QEMU'nun kullanıcı modu ağında sorun olmuyor; gerçek bir ağda paket kaybı döngüsüne yol açar.
- RTO sabit 1 sn'den başlar, RTT ölçümü yok; sırasız segment tamponlama ve seçmeli ACK yok; pencere ölçekleme yok (en çok 64 KiB bildirilebilir, kullanılan 32 KiB).
- Hızlı yeniden gönderim go-back-N: tek kayıpta uçuştaki tüm parçalar yeniden gider.
- TCP bayrakları yalnızca temel seçenekleri işler (MSS); zaman damgası, SACK yok. Urgent işaretçisi yok sayılır.
- Bağlantı ve ISS rastgeleliği zayıf (zamanlayıcı + sayaç); güvenlik hedefi değil.
- `bind` çakışmasını `listen` anında denetler (iki soket aynı porta `bind` olabilir, ikincisi `listen`'de `EADDRINUSE` alır). `getsockname`/`getpeername`/`getsockopt`, `SO_REUSEADDR`, bloklamasız soket (`O_NONBLOCK`) ve `poll`/`select` yok.
- Yerel (loopback) TCP yok: guest kendisine bağlanamaz.
- Bağlantı kapatılırken uygulama kapatıp bekleyen veriyi göndermeye çalışır; karşı taraf kaybolursa 30 sn'lik bekleme sınırı sonrası zorla kapanır.
- `httpd` tek iş parçacıklı/sıralı, yalnızca `GET`; `wget` yönlendirme (3xx) izlemez, ad çözümleme yok (DNS sonraki adım, madde B).
- `sendto`/`recvfrom` ile TCP: `recvfrom` tek çağrıda en çok 2048 bayt döndürür.
