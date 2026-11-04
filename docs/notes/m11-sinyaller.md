# Sinyaller ve Ctrl-C

## Ne yapıldı

- Süreç grupları: Her sürecin bir `pgid`'si var; `fork` miras alır, `setpgid` (Linux numarası 109) çağıran süreci ya da çocuğunu bir gruba alır, `spawn` yeni grup lideri yapar.
- Sinyal gönderme: `kill(pid, sinyal)` (62): pid > 0 o süreç, 0 çağıranın grubu, < -1 o grup; sinyal 0 yalnızca varlık denetler (`ESRCH` yoksa).
- Teslim: Hedefe `pending_signal` işlenir. Hedef bir şey bekliyorsa (`Blocked` ya da `Sleeping`) hemen `Ready` yapılır. Bekleme döngüleri (`WaitQueue::wait_until`, `wait`, `sleep`, boru yazma) bekleyen sinyali görünce erken döner. Süreç, ring 3'e dönmeden hemen önce sonlandırılır: syscall sonunda (`syscall_dispatch`) ve kullanıcı kodunu bölen kesmenin sonunda (`interrupt_handler`). Çıkış kodu 128 + sinyal numarası.
- TTY: Ön plan süreç grubu (`tcsetpgrp`, bu OS'a özgü çağrı 402). Ctrl-C bu gruba `SIGINT` gönderir; ön planda iş yoksa yalnızca satırı iptal edip boş bir satır gönderir (kabuk yeni istem basar).
- Kabuk: Her boru hattı kendi süreç grubunda çalışır (ilk çocuk lider). Komut çalışırken kabuk ön plan grubunu o gruba ayarlar, bitince 0'a çeker. Böylece Ctrl-C komutu durdurur ama kabuğu öldürmez.
- Yeni programlar: `sleep SANIYE`, `kill [-SINYAL] PID...`, `spin` (kullanıcı modunda sonsuz döner), `sigtest` (kernel açılış testi).
- `SIGCHLD` ve `SIGWINCH` yok sayılır; diğer her sinyalin varsayılan eylemi sonlandırma.

## Neden böyle

- Teslim noktaları: Tek çekirdekte bir süreç ya şu an çalışıyordur (kesilen kod ring 3 ise kesme sonunda kontrol edilir; ring 0'da bir syscall'ın içindeyse syscall sonunda) ya da bir yerde bekliyordur (uyandırılır ve aynı yoldan geçer). Bu iki nokta yeterli; "şimdi öldür" yaklaşımı (başka bir görevin adres alanını yok etmek) yarış ve serbest bırakma sorunları doğururdu.
- Bekleme döngülerinde sinyal kontrolü, "yarım kalmış blok" sorununu çözer: Aksi halde bir `read` içinde bloklanmış süreç, veri hiç gelmeyeceği için sinyali asla göremezdi.
- Ön plan grubunun kabuk tarafından yönetilmesi, Unix'in iş kontrolü modelinin sade hali. Kabuğun sinyali yok saymasını beklemek yerine ön plan grubunun dışında tutuyoruz (henüz `sigaction` işleyicileri yok).

## Nasıl doğrulandı

- Kernel açılış testi `sigtest` (13 adım): döngüdeki (syscall yapmayan) çocuk `SIGTERM` ile (kodu 143), uyuyan çocuk `SIGKILL` ile (137), boruda `read` ile bekleyen çocuk `SIGINT` ile (130) sonlandı; `setpgid` ile iki sürecin grubu tek `kill(-grup)` ile sonlandı; olmayan sürece/gruba `ESRCH`; sonlanmış sürece sinyal 0 `ESRCH`. Test sonunda frame ve görev sayıları başlangıçla aynı.
- Uçtan uca `tests/signal_test.py` (8 adım): kabukta `sleep 60`, `spin`, `spin | cat` ve `c-hello | sleep 60` Ctrl-C ile anında (0,0 sn) durdu ve `[cikis kodu 130]` yazıldı; boş istemde Ctrl-C kabuğu öldürmedi (yeni istem geldi, sonraki komut çalıştı); `kill 99999` hata verdi.
- Negatif kontrol: TTY'nin `SIGINT` göndermesini geçici olarak kapatınca `signal_test.py` zaman aşımıyla düştü; geri alınca geçti.
- Diğer testler (`shell_test.py`, `tcc_test.py`, `disk_test.py`) regresyonsuz geçti.

## Bilinen sınırlar

- Kullanıcı sinyal işleyicisi yok: `rt_sigaction`/`rt_sigprocmask` başarı döner ama hiçbir şey yapmaz; programlar sinyali yakalayamaz, yok sayamaz, bloklayamaz. `SIGSTOP`/`SIGCONT` (durdurma, `Ctrl-Z`) yok.
- Kabukta arka plan (`&`) ve iş denetimi (`jobs`, `fg`) yok; bu yüzden `kill` ile başka bir süreci kabuktan gerçek anlamda hedeflemek, ikinci bir terminal olmadan zor.
- Bir sürece bekleyen sinyal yalnızca kullanıcı moduna dönerken uygulanır. Hiç çalışmamış yeni bir süreç ilk syscall'ına kadar sinyali görmez.
- Tek bir "bekleyen sinyal" alanı var: aynı anda iki sinyal gelirse sonuncusu kalır.
