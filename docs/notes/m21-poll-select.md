# poll / select

## Ne yapıldı

- `src/poll.rs` (yeni): `poll` (7), `select` (23), `pselect6` (270), `ppoll` (271). Hepsi tek çekirdeğe iner: `wait(entries, zaman_aşımı)`.
- `Handle::poll_mask() -> u32` (varsayılan: `POLLIN | POLLOUT`, yani normal dosya gibi hep hazır). Uygulayanlar:
  - boru okuma ucu: veri varsa `POLLIN`, yazıcı kalmadıysa `POLLHUP`; yazma ucu: yer varsa `POLLOUT`, okuyucu kalmadıysa `POLLERR`;
  - konsol (TTY): okunacak satır ya da dosya sonu varsa `POLLIN`, `POLLOUT` hep;
  - UDP soketi: kuyrukta datagram varsa `POLLIN`; TCP: dinleyicide kabul kuyruğu doluysa `POLLIN`; bağlı soketlerde okunacak veri / FIN / kapanma
    `POLLIN`, gönderim tamponunda yer varsa `POLLOUT`, hata `POLLERR`, iki yönlü kapanma `POLLHUP`; bağlanmamış soket `POLLOUT | POLLHUP` (Linux gibi).
- Bekleme: tek bir genel "üretim sayacı" (`GENERATION`). Hazır olma durumunu değiştirebilecek her yer durumu değiştirdikten SONRA `poll::notify()`
  çağırır (boru okuma/yazma/kapanma, TTY satırı, UDP datagramı, TCP segmenti / dinleyiciye bağlantı / zamanlayıcı kaynaklı durum değişimi).
  `wait` sayacı okur, tanımlayıcıları tarar, hiçbiri hazır değilse `sleep_unless(kalan, sayaç değişti mi)` ile uyur; `notify` sayacı artırıp
  bekleyenleri `wake_sleeping` ile uyandırır. Net.rs'teki `NET_WAITERS` desenin genellemesi.
- Sinyal gelirse `EINTR` (bu çağrılar `SA_RESTART` ile yeniden başlatılmaz, Linux gibi). Zaman aşımı vuruş (10 ms) çözünürlüğünde, yukarı yuvarlanır;
  `poll(…, 0)` yalnızca tarar, negatif süre / `NULL` zaman aşımı sonsuz bekler.
- `select`: 1024 tanımlayıcıya kadar, `fd_set` 64 bitlik sözcüklerle; geçersiz tanımlayıcı `EBADF`. `poll`: geçersiz tanımlayıcı `POLLNVAL`, negatif `fd` yok sayılır.
- Tanımlayıcı tablosu sınırı 64'ten 256'ya çıkarıldı (çok sözcüklü `select` kümesini sınamak için fd ≥ 64 gerekti).
- `nc` tek süreç oldu: stdin ve soketi `poll` ile birlikte bekler (eskiden `fork` ile iki süreç, `kill` ile sonlandırma). Kullanıcı kütüphanesine `poll`/`PollFd` eklendi.
- `user/c/polldemo.c` (musl) ve `tests/poll_test.py`.

## Neden böyle

- Genel sayaç + herkesi uyandırma: ince taneli (tanımlayıcı başına) kuyruk her `Handle` uygulamasına kayıt/silme karmaşıklığı getirirdi. Burada
  yanlış uyanma ucuz (bir tarama), doğruluk kolay: sayaç okunduktan sonra gelen her olay ya taramada görülür ya da sayacı değiştirir; denetim
  kesmeler kapalıyken yapıldığından uyandırma kaybolmaz.
- `notify` her zaman durum DEĞİŞTİKTEN sonra ve kilit tutulmadan çağrılır; `WAITERS` kilidi altında scheduler kilidi alınır (`WAITERS → SCHEDULER`),
  `poll.rs` dışında `WAITERS`i alan yer yok, yani ters sıra oluşamaz (SCHEDULER tutulurken `notify` çağıran bir yol aranıp bulunmadı; kernel genelinde "scheduler kilidi altında Handle düşürme" yasağı bunu korur).
- Sayaç tabanlı uyku `WaitQueue::wait_until`'dan ayrıdır: o yalnızca tek koşulu bekler, sinyal ve zaman aşımı birlikte gerekince `sleep_unless` daha uygun.

## Nasıl doğrulandı (`tests/poll_test.py`, QEMU içinde, gerçek karşı taraflarla)

- Yerel (`c-polldemo`, 25 adım): boş boruda `poll(50 ms)` 0 döner ve 40–300 ms sürer; `poll(0)` hemen döner; `POLLIN`/`POLLOUT`; `select`, `ppoll`, `pselect`
  zaman aşımları; iki borudan yalnızca ikincisi hazır; fd 70'te `select` (ikinci sözcük); geçersiz fd (`POLLNVAL`, `select` `EBADF`, negatif fd);
  yazıcı kapanınca `POLLHUP` + `read` 0; okuyucu kapanınca `POLLERR`; çocuk süreç 100 ms sonra yazınca `poll(-1)` ve `select(NULL)` uyanır; dolu boru
  (4096 bayt) `POLLOUT` vermez, okuyucu boşaltınca verir; `SIGALRM` hem `poll` hem `select`'i `EINTR` ile keser (~1 sn).
- TTY: 300 ms zaman aşımı, sonra 0,7 sn sonra gelen satırla `poll` 3 sn içinde (zaman aşımını beklemeden) uyanır.
- TCP (ana makine ile): bağlı soket `POLLOUT`; karşı taraf 600 ms susarken 200 ms zaman aşımı; cevap gelince `POLLIN`; karşı taraf kapatınca `POLLIN` + `read` 0;
  dinleyici soket `poll` ile bağlantı bekler, kabul edilen soket `select` ile veri bekler, yankılama.
- `tcp_test` (nc'nin yeni tek süreçli hâliyle: yankı, 100 KB / 400 KB yükleme, kayıplı hat) ve diğer testler regresyonda.
- Negatif kontrol: üç `notify()` noktası ayrı ayrı kaldırıldı. Boru: `poll(-1)` hiç uyanmadı, test zaman aşımına uğradı. TCP: `c-polldemo tcp` düştü.
  TTY: ilk denemede kaçtı — mutantta ikinci `poll` zaman aşımını (10 sn) bekleyip son taramada veriyi bulduğu için SONUÇ doğruydu; yalnızca gecikme yanlıştı.
  Teste gecikme sınırı (3 sn) eklenince düştü. Ders: bekleme testlerinde sonucun yanında UYANMA SÜRESİ de denetlenmeli.
- İlk testte bulunan hata test varsayımıydı: fd tablosu 64 girişliydi, `dup2(…, 70)` başarısız oldu.

## Bilinen sınırlar

- `ppoll`/`pselect6` sinyal maskesi yok sayılır (atomik maske değişimi yok). `select` kalan süreyi geri yazmaz. `epoll` yok.
- Zaman aşımı çözünürlüğü 10 ms; her olay tüm bekleyenleri uyandırır (çok sayıda bekleyen sürecin olduğu bir sistemde ölçeklenmez).
- Dosya (`ext2`, `tar`, RAM) ve `/dev/null` her zaman hazır sayılır; `POLLPRI`/`select` istisna kümesi hiç hazır olmaz.
- TCP'de bağlanma sırasında (`SynSent`) bloklamasız `connect` yok; `poll_mask` yalnızca kurulmuş/kapanmış durumları bilir.
- SMP'de `notify`/`sleep_unless` ikilisinin atomikliği büyük kilitle tek çekirdeğe güveniyor (bkz. H6).
