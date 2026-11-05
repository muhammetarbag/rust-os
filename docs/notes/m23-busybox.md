# busybox uyumluluğu

## Ne yapıldı

- `tools/build-busybox.sh`: busybox 1.36.1'i (busybox.net'ten indirilir; sha256 çıktıya basılır, güvenilir bir referansla doğrulanmadı) `third_party/musl` ile
  statik derler, `third_party/busybox/busybox` olarak kurar (git'e girmez). Yapılandırma `allnoconfig` + seçili applet'ler (çekirdek başlığı gerektiren ağ/mount araçları yok):
  `ash` (+ aritmetik, iş denetimi, alias), `ls cat head tail wc sort uniq cut tr grep egrep fgrep sed awk find xargs tar diff cmp cp mv rm mkdir rmdir touch tee basename dirname
  expr seq printf test sleep true false env yes rev tac od md5sum sha256sum ln readlink pwd echo which truncate dd stat hexdump gzip gunzip` (55 applet). `BB_WORK=dizin` ile
  derleme dizini saklanır (yapılandırmayı incelemek için).
- `run.sh`: varsa `/bin/busybox` olarak initrd'ye girer; `tests/data/*.sh` betikleri `/usr/share/test/` altına kopyalanır. Applet'ler `busybox <applet>` ile ya da
  `busybox ash` içinden çağrılır. `/bin` altındaki kendi araçlarımızın (`ls`, `cat`, `mkdir` ...) yerine geçmez; ash PATH'inde kendi araçlarımız önce bulunur.
- Çekirdek: busybox'ın ortaya çıkardığı eksikler giderildi:
  - `rt_sigsuspend` (130): geçici maskeyle bekler; özgün maske sinyal çerçevesine yazılır (`SignalState::saved_mask`), `sigreturn` geri yükler; sinyal yok sayılırsa maske hemen geri gelir.
    Eksikken `ash` `wait` içinde `ENOSYS` ile meşgul döngüye giriyordu.
  - `stat`: `st_dev`/`st_ino` artık gerçek (`vfs::Stat.ino/dev`, `Resolved::stat`: i-node numarası ve dosya sistemi örneğinin adresi). Hepsi 0 olduğundan `tar` her dosyayı
    "arşivin kendisi" sanıp atlıyordu.
  - `chown`/`fchown`/`lchown`/`fchownat` (92, 93, 94, 260): sahiplik kavramı yok, `chmod` gibi kabul edilip yok sayılır (`tar x` ister).
  - `link`/`symlink` (86, 88): `EPERM` (bağ desteklemeyen dosya sistemleri gibi); eskiden `ENOSYS` günlüğü basıyordu.
- `tests/busybox_test.py`, `tests/data/busybox.sh`.

## Nasıl doğrulandı

- Aynı `tests/data/busybox.sh` betiği ana makinede (aynı statik ikili, `busybox ash`) ve OS içinde (`busybox ash /usr/share/test/busybox.sh /tmp/w`) çalışır; 141 satırlık
  çıktı satır satır karşılaştırılır ve birebir aynıdır. Kapsam: `sort` (`-r -u`, `| uniq -c`), `sed` (`s///g`, `-n p`, `/d`, çoklu `-e`), `awk` (toplam, alan, `printf`, döngü),
  `grep` (`-c -v -n -E`), `cut tr rev tac wc head tail`, `find` (`-name`, `-type`), `xargs`, `tar` (oluştur, listele, aç), `diff`/`cmp`, `expr seq printf`, `md5sum`/`sha256sum`,
  `gzip`/`gunzip` (dosya ve boru), `cp mv rm`, `od`, `hexdump`, `dd`, `truncate`, `yes`, `which`, 20 000 satırlık boru hatları ve `sort -n`; `ash` dili: `while`/`for`/`case`, fonksiyon,
  `$((…))`, `${v:-varsayılan}`, `$(…)`, `&&`, `test`.
- Etkileşimli `busybox ash` (terminal üzerinden): komut ve aritmetik, çıkış durumu, `sleep 1 &` + `wait`, borular, glob + applet boru hattı, `exit` ile OS kabuğuna dönüş.
- Test boyunca hiçbir `[ENOSYS]` satırı yok.
- Negatif kontroller: `st_ino`yu 0'a sabitleme, `rt_sigsuspend`'i kaldırma ve `chown`u kaldırma — üçü de yakalandı: `st_ino` sıfır (betik çıktısı farkı: `tar` arşivi atlıyor), `rt_sigsuspend` yok (`wait` adımı zaman aşımı), `chown` yok (betik farkı ve `[ENOSYS]` denetimi).
- İlk koşuda bulunan test hataları: betikteki çıplak `mkdir`/`touch` PATH'te bizim `/bin/mkdir`i buldu (busybox'ınkini değil; `-p` desteği yok) — `busybox` önekiyle düzeltildi;
  interaktif çıktıda sayı `# 5` biçiminde (ash istemiyle aynı satır).

## Bilinen sınırlar

- Etkileşimli `ash` "can't access tty; job control turned off" der: `/dev/tty` yok, ash terminal denetimini (`tcsetpgrp` ile kendi süreç grupları) kuramaz. Betik ve `-c` kullanımı etkilenmez.
  Satır düzenleme (`FEATURE_EDITING`) derlenmedi; satır disiplini çekirdeğin TTY'sinden gelir.
- Sabit ve sembolik bağlar yok (`ln` ve `ln -s` `EPERM`). `readlink -f` yapılandırmada kapalı. İzin/sahiplik yok (hep 0755, uid 0).
- Ortam değişkenleri geçirilmediği için (roadmap-3 H2 sınırı) `ash` PATH'i varsayılandır (`/sbin:/usr/sbin:/bin:/usr/bin`); applet'ler `busybox <ad>` ile çağrılır, `ls` gibi çıplak adlar
  bizim `/bin` araçlarımıza gider.
- Seçilmemiş applet'ler (ağ, `mount`, `ps`, `top`, `vi`, `less` ...) denenmedi; `/proc` yok. Yapılandırma sabittir, ek applet için `tools/build-busybox.sh` listesine eklenip yeniden derlenir.
- `rt_sigsuspend`: yok sayılan bir sinyal çağrıyı Linux'tan farklı olarak `EINTR` ile bitirir (Linux beklemeye devam eder).
