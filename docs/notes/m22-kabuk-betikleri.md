# Kabuk betikleri

## Ne yapıldı

- `user/src/bin/sh.rs` yeniden yapılandırıldı (~2000 satır, hâlâ ayırıcısız: sabit diziler ve `.bss` tamponları). İş denetimi (`jobs`, `fg`, `bg`,
  Ctrl-C/Ctrl-Z) ve boru hattı/yönlendirme çekirdeği aynı kaldı; üstüne dil katmanı geldi:
  - Tırnaklar `'..'`, `".."`, `\x`; `#` yorum; `;`, `&&`, `||`, arka plan `&` (satır ortasında da).
  - Değişkenler: `NAME=değer`, `$NAME`, `${NAME}`, `$?`, `$#`, `$$`, `$0`-`$9`, `$@`/`$*`; `export`, `unset`, `shift`, `read NAME`.
  - Komut yerine koyma `$(komut)` (iç içe olabilir): alt süreç + boru, çıktının sonundaki satır sonları atılır. Tırnaksız sonuç boşluktan sözcüklere bölünür.
  - Glob: `*`, `?`, `[abc]`, `[a-z]`, `[!x]`, son yol bileşeninde (`dizin/*.c`); gizli dosyalar yalnızca `.` ile başlayan desende; sonuç bayt sırasıyla sıralı;
    eşleşme yoksa desen olduğu gibi kalır; tırnaklı karakterler genişlemez.
  - Yerleşik komutlar: `cd exit jobs fg bg help test [ true false : export unset shift read break continue`. `test`/`[`: `-e -f -d -s -r -w -x -z -n`,
    `= != -eq -ne -lt -le -gt -ge`, başa `!`.
  - Denetim yapıları: `if/elif/else/fi`, `while/until/do/done`, `for x in ...; do ...; done` (`in` yoksa konumsal parametreler), `break [n]`, `continue [n]`; iç içe.
  - Betik: `sh dosya [argümanlar]`, `sh -c 'komut' [ad [argümanlar]]`; çekirdekte `execve` artık `#!yorumlayıcı [seçenek]` ile başlayan dosyaları açar
    (`src/process.rs` `build_image_nested`, en çok 4 iç içe düzey), yani `chmod` olmadan `/tmp/betik.sh` doğrudan çalışır.
  - Etkileşimli kabukta eksik komut (`if ...` açık, tırnak açık) `> ` devam istemi verir.
- Betik kipinde (`sh dosya`, `-c`, `$(...)`) kabuk terminal süreç grubuna dokunmaz (`tcsetpgrp`/`setpgid` yok); alt süreçler betiğin grubunda kalır, Ctrl-C hepsine gider.
  `[cikis kodu N]` mesajı yalnızca etkileşimli kabukta basılır.
- Çıkış durumu: son aşamanın kodu; sinyalle ölenler `128 + sinyal`; bulunamayan komut 127; sözdizimi hataları 2.
- Çekirdek/kütüphane yan değişiklikleri: `exec` argüman sınırı 32 → 96 ve 6 KiB (kullanıcı) / 16 KiB (çekirdek) argüman metni; `ELOOP` hata kodu.
- `tests/script_test.py` (84 adım); `tests/run_all.py`'ye eklendi.

## Neden böyle

- Betik "öğelere" bölünür (`;` ve satır sonu, tırnak ve `$( )` bilinçli); `then`, `else`, `do` gibi anahtar sözcükler ayrı öğe olur. Yürütücü bu düz diziyi
  anahtar sözcükleri sayarak (iç içe bloklara girmeden) yinelemeli işler. Tek parçalı bir sözdizimi ağacı yerine bu yol bellek ayırıcı olmadan kolay ve
  etkileşimli devam istemini de bedavaya verir (açık blok sayısı = `if/while/until/for` eksi `fi/done`).
- Genişletme, ayrıştırmadan ÖNCE sözcük sözcük yapılır ve sonuç bir alana (`Arena`) yazılır; mevcut `parse`/`launch` bu alandan çalışır. Böylece boru hattı ve
  iş denetimi kodu neredeyse hiç değişmedi.
- `$(...)` için `fork` + yorumlayıcıyı doğrudan çağırma: ayrı `sh` süreci başlatmaya gerek yok, değişkenler çocukta görünür (çocuktaki atamalar ebeveyne dönmez, POSIX gibi).
- `#!` desteği çekirdekte, çünkü kullanıcı alanında `exec` hatasından sonra yeniden deneme her program için ayrı yazılırdı; tek yerde çözülür.

## Eski testlere etkisi (bilerek yapılan davranış değişiklikleri)

İlk tam regresyonda 18 testten 5'i düştü; hepsi yeni kabuğun bilinçli farklarındandı ve beklentiler yeni davranışa göre güncellendi (zayıflatılmadı):
- `tcc_test`: C kaynağını tırnaksız `echo int main(){return 3;} > t.c` ile yazıyordu; `;` artık komut ayırıcı olduğundan kaynak tırnak içine alındı.
- `jobs_test`: `echo a & echo b` eskiden "sözdizimi hatası" idi; artık satır ortasında `&` geçerli (iki komut da çalışır), test bunu denetliyor.
- İş tablosu ve bitiş bildirimleri arka plan işlerini eskisi gibi `komut &` biçiminde gösterir (`jobs_test`, `net_test`, `tcp_test` bunu bekliyor); yeni kabuk önce `&`siz yazmıştı, düzeltildi.
- Argümansız `exit`: etkileşimli kabukta 0 (QEMU çıkış kodu testleri buna dayanıyor), betikte POSIX gibi son komutun durumu.

## Nasıl doğrulandı (`tests/script_test.py`, QEMU içinde)

- Tırnaklar (bayt sayısıyla: `echo 'a   b' | wc` 6, tırnaksız 4), değişkenler (tanımsız, `${}`, tek/çift tırnak, kaçış), `$?` (0/1/127), `;`, `&&`, `||` zincirleri,
  satır ortasında `&`; `$(...)` (iç içe, sözcük bölme, çok satırlı çıktı, atamada); glob (`*`, `?`, `[ab]`, `[!a]`, eşleşmeyen, tırnaklı, gizli, `/bin/c-*`);
  `test`/`[`/`!`/tam sayı karşılaştırmaları; `if/elif/else`, `for` (liste, glob, `$( )`, tırnaklı boşluk), `break`, `continue`, `break 2`, iç içe döngü, `until`, `while false`;
  çok satırlı giriş (`> ` istemi), açık tırnak devam istemi, tek başına `fi` sözdizimi hatası.
- Betik: `echo '...' >> /tmp/s.sh` ile OS içinde yazılan betik `sh /tmp/s.sh x y` ve doğrudan `/tmp/s.sh p q` (`#!/bin/sh`) ile çalışır: `$#`, `$1`, `$2`, `"$@"`,
  `$0`, yorum satırları, satır sonu yorumu, `exit 7` ve sonrasının çalışmaması, `sh -c` (`$0`, `$1`, `shift`), `read`, çıkış kodunun üst kabuğa dönmesi.
- Eski davranış: `shell_test`, `signal_test`, `jobs_test`, `jobctl_test` ve tüm diğerleri regresyonda.
- Hata düzeltmeleri bu işte: tek başına `fi`, "tamamlanamadı" yerine sözdizimi hatası vermeli; `wc` ile bayt beklentileri iki testte yanlış yazılmıştı (test hatası).
- Negatif kontroller (kod bilerek bozuldu, test düştü, kod geri yüklendi): `&&` mantığı ters (7 adım düştü), `$()` çıktı sonu satır sonu kırpma kapalı (4),
  `until`ı `while` gibi çalıştırma (1), `break` döngüyü durdurmuyor (2). Beşincisi, gizli dosyaları glob'a katmak, ilk denemede KAÇTI: `echo *` çıktısı
  (`.hidden a.txt b.txt c.log`) beklenen alt dizgiyi (`a.txt b.txt c.log`) içeriyordu. Teste `echo * | wc` (tam 3 sözcük / 18 bayt) eklenince düştü.
  Aynı koşuda arka plan (`&`) testinin çıktısı isteme yarışabildiği görüldü; `sleep 1` ile deterministik yapıldı.

## Bilinen sınırlar

- Ortam değişkeni yok: `export` yalnızca kabuk değişkenini kurar, çocuk süreçlere `envp` iletilmez (`exec` boş ortam geçirir). `VAR=x komut` öneki atamayı KALICI yapar.
- Yok: fonksiyonlar, `case`, `$((aritmetik))`, `${VAR:-varsayılan}` gibi parametre biçimleri, `2>&1`, `<<` here-document, `~`, ters tırnak `` `komut` ``, `.`/`source`,
  `wait`, `set`, `eval`, `trap`, `!` önek (yalnızca `test` içinde), `{ ...; }` grupları, denetim yapılarının çıktısını boruya/yönlendirmeye bağlamak
  (`for ... done | sort`, `done > dosya`), `if` koşulunda `&`.
- Sınırlar: betik 32 KiB, komut parçası başına 512 öğe, bir komutta 96 argüman, sözcük 512 bayt, değişken değeri 192 bayt, en çok 48 değişken, `$()` çıktısı 4 KiB,
  glob eşleşmesi 128 dosya (ad en çok 47 bayt), `for` listesi 96 sözcük / 4 KiB. Aşılınca açık bir hata mesajı basılır (sessiz kesme yok, glob eşleşmeleri hariç: 128'den fazlası atılır).
- `$(...)` içindeki `exit` yalnızca alt süreci bitirir. Betikteki `read` stdin'i bayt bayt okur.
- Etkileşimli kabukta satır düzenleme yok (tty'nin satır disiplini kullanılıyor), yani geçmiş ve tamamlama yok.
