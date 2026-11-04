# M7: terminal, borular ve kabuk

## Ne yapıldı

- `src/waitqueue.rs`: Bekleme kuyruğu. Görev bir koşul sağlanana kadar `Blocked` olarak uyur; koşulu değiştiren taraf `wake_all` çağırır.
- `src/keyboard.rs`: PS/2 scancode set 1 → ASCII (ABD düzeni, Shift ve Ctrl takibi).
- `src/tty.rs`: Satır disiplini. Yazılan satır düzenlenir (Backspace), yankılanır (echo), Enter'la okuyuculara açılır, Ctrl-D boş satırda dosya sonu üretir, Ctrl-C yazılan satırı iptal eder. Klavye (IRQ1) ve seri port (IRQ4) aynı TTY'yi besler.
- `src/pipe.rs`: Sınırlı (4 KiB) bloklayan boru; okuma ve yazma uçları ayrı nesne.
- Çalışma dizini: `chdir`, `getcwd`, göreli yollar; `fork` miras alır.
- `execve(path, argv, envp)`: Argümanlar yeni sürecin yığınına SysV düzeninde yazılır (`argc`, `argv[]`, NULL, `envp`, `auxv`).
- `user/`: `_start` assembly başlangıcı (`argc`/`argv` ayrıştırıp programın `main`'ini çağırır), `entry!` makrosu, `pipe`/`chdir`/`getcwd`/`exec(path, args)` sarmalayıcıları.
- Programlar: `sh`, `ls`, `cat`, `echo`, `mkdir`, `rm`, `pwd`, `wc`, `grep` (artı test programları).
- Açılış akışı: Kernel testlerinden sonra `/bin/sh` başlatılır; `exit` ile kabuk çıkınca `isa-debug-exit` ile QEMU kapanır.
- `tests/shell_test.py`: Kabuğu seri porttan süren uçtan uca test.

## Neden böyle

- Bloklayan G/Ç: `read` bir veri gelene kadar görevi `Blocked` yapar ve başka göreve geçer. Uyanma kaybı olmaması için "koşul hazır mı?" kontrolü ve uyutma kesmeler kapalıyken yapılır; tek çekirdekte bu, bu iki adımın arasına başka kod girmeyeceğini garanti eder.
- Boru uçlarının ömrü: Sayaç "açık dosya nesnesi" başınadır, tanımlayıcı başına değil. Bir ucu `dup2`/`fork` ile çoğaltmak aynı nesneyi paylaşır; ucun kapanması (okuyucuya dosya sonu ya da yazıcıya `EPIPE`) ancak tüm kopyalar kapanınca olur. Kabukta bu yüzden her çocuk, kullanmadığı uçları `close` eder; yoksa `wc` gibi bir okuyucu dosya sonunu hiç görmezdi.
- TTY kesme bağlamında çalışır: `tty::input` IRQ'dan çağrılır, echo için seri kilidini ve satır arabelleği için heap'i kullanır. Kilitler kesmeleri kapattığı için bu güvenli; kilit tutan kod bir IRQ tarafından bölünemez.
- Seri girişi: QEMU `-serial stdio` ile terminalin klavyesi seri porta bağlanır; bu yüzden ayrı bir ekran sürücüsü olmadan da etkileşimli kabuk ve otomatik test mümkün.
- Linux'a benzeyen `wait4`/`execve`/`pipe`/`chdir` numaraları M8'deki libc portu için hazırlık.

## Nasıl doğrulandı

- `tests/shell_test.py` (20/20 geçti): `echo`, `ls /bin`, `mkdir`, `>` ve `>>` yönlendirme, `cat`, boru (`cat f | wc`), 3 aşamalı boru (`echo a | cat | cat | wc`), `ls /bin | grep fs | wc`, `cd`, `pwd`, göreli yollar, `grep` (dosya ve `<`), hata durumları (`cat /yok` ve `[cikis kodu 1]`, bilinmeyen komut `127`), Backspace ile satır düzenleme, `wc` + Ctrl-D (`1 2 8`), `exit` sonrası QEMU kapanması.
- PS/2 klavyesi: QEMU monitöründen `sendkey` ile `echo Hi!` (Shift dahil) gönderildi, kabuk `Hi!` yazdı.
- Kernel açılış testleri (hello, crash, privileged, badptr, forktest, fstest) bu mimaride de geçiyor. `exec` artık `argv` taşıyor (`argc=3` görüldü).
- İlk denemede `fstest` 8 girişlik bir dizi yüzünden düştü (artık `/bin`'de 16+ program var); dizi büyütüldü. Test betiğinin kendi hataları da (çıkış sonrası çıktıyı okumama, `wc` için istem beklemesi) düzeltildi.

## Bilinen sınırlar

- Sinyal yok: Ctrl-C yalnızca satırı iptal eder, çalışan programı durdurmaz. Yazıcısız boruya yazmak `EPIPE` döner (SIGPIPE yok).
- Etkileşimli kullanımda ekran yok (framebuffer konsolu yok); yalnızca seri terminal çalışır. PS/2 klavyesi çalışır ama çıktı seri porta gider.
- Kabukta `&` (arka plan), değişkenler, tırnak işaretleri, joker karakterler, komut geçmişi ve ok tuşları yok.
- `execve` ortam değişkeni (`envp`) geçirmiyor; `auxv` boş.
- TTY satır modu (canonical) tek; ham mod (raw) ve `ioctl`/`termios` yok.
- Boru kapasitesi sabit 4 KiB, TTY satır arabelleği en çok 1024 bayt.
