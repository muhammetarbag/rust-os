# Dosya sistemi tamamlayıcıları, araçlar ve ed

## Ne yapıldı

- Gerçek saat: `src/time.rs` açılışta CMOS RTC'yi okur (QEMU'da ana makinenin UTC saati; BCD/ikili ve 12/24 saat biçimleri, güncelleme sürerken okumama), sonrası PIT vuruşlarıyla ilerler. `clock_gettime(CLOCK_REALTIME)`, `gettimeofday` ve `time` artık duvar saatini verir (eskiden açılıştan beri süre; MONOTONIC hâlâ öyle).
- Zaman damgaları: `Stat.mtime`. ramfs her düğümde tutar (oluşturma, yazma, kısaltma, taşıma günceller), ext2 i-node'un atime/ctime/mtime alanlarını yazar/okur, tar ve aygıtlar 0 döner. `fstat`/`stat` `st_atim/st_mtim/st_ctim` saniye alanlarını doldurur.
- `Filesystem` arayüzüne `set_size`, `set_mtime`, `rename` eklendi (varsayılan `EROFS`). Yeni sistem çağrıları (Linux numaraları): `rename` 82, `truncate` 76, `ftruncate` 77, `fsync` 74 / `fdatasync` 75, `utimensat` 280 (`times` boşsa şimdi; `UTIME_NOW`/`UTIME_OMIT`; yol boşsa `dirfd` bir açık dosyadır = `futimens`; yalnızca `AT_FDCWD`).
  - ramfs `rename`: aynı dosya sistemi içinde dosya/dizin; hedef varsa uyumlu türdeyse (dosya/dosya, boş dizin/dizin) değiştirilir; dizini kendi altına taşıma `EINVAL`.
  - ext2 `rename`: dizinler arası taşıma dahil. Hedef varsa `remove_node` ile silinir; dizin taşınırsa `..` girişi yeni ebeveyne çevrilir ve iki ebeveynin bağlantı sayıları güncellenir; ".." zincirinden "kendi altına taşıma" denetlenir.
  - ext2 `set_size`: kısaltırken artan blokları serbest bırakır (`clear_mapping` doğrudan/dolaylı işaretçiyi siler; boşalan dolaylı tablolar bırakılır), son bloğun kuyruğunu sıfırlar (sonradan uzatılınca eski veri görünmesin), 0'a kısaltma `free_all_blocks`; uzatırken yalnızca boyutu artırır (boşluklu dosya, okununca sıfır).
  - `vfs::rename`: iki yol farklı dosya sistemindeyse `EXDEV`, bağlama noktası/kök için `EBUSY`.
- Araçlar (hepsi `no_std`, ayırıcısız; büyük işler `.bss` statik tamponlarla): `cp`, `mv` (EXDEV'de kopyala + sil), `touch`, `truncate -s`, `date`, `ls -l` (tür, boyut, UTC tarih, ad), `head`, `tail`, `sort [-r -n -u]`, `uniq [-c]`, `tee [-a]`, `more` (dosya verilirse 20 satırlık sayfalar), ve satır düzenleyici `ed`.
- `ed DOSYA`: adresler `N . $ N,M ,`; komutlar `p n = a i c d s/eski/yeni/ w [dosya] q Q h`; ekleme kipi `.` ile biter; satırlar stdin'den okunur (terminal ya da `ed dosya < betik`, çünkü okuyucu bir `read`ın birden çok satır getirmesini yönetir). Kaydedilmemiş değişiklikle `q` uyarır, ikinci `q` çıkar. Sınır 128 KiB metin, 1024 bayt satır.
- Kullanıcı kütüphanesi: `rename`, `truncate`, `ftruncate`, `fsync`, `touch`, `set_mtime`, `time_now`, `civil_from_unix`, `join_path`, `basename`, `is_dir`, `copy_file`, `read_to_end`, `StaticBuf`. `tests/tools_test.py`.

## Neden böyle

- RTC okumak, saat için en az kod: PIT yalnızca açılıştan beri vuruş sayar. Ağ zaman sunucusu gerekmez; QEMU RTC'yi ana makinenin UTC saatiyle başlatır, testler bunu ana makine saatiyle karşılaştırabilir.
- `utimensat` tek zaman damgası (mtime): atime/ctime ayrı tutmanın bu OS'ta bir kullanıcısı yok; ext2'de üçü birlikte güncellenir.
- ext2 kısaltmada boşalan dolaylı tabloları bırakmak: bunlar `sectors`ta sayılı ve `e2fsck` için geçerli kalır; tamamen boş tabloyu bulup serbest bırakmak ek karmaşıklık, kazanç küçük. Sıfıra kısaltma her şeyi serbest bırakır.
- Editör `ed`: tek bir ince terminal satır disiplini (satır düzenleme, echo) üzerine kurulu, ekranı yönetmeye ihtiyaç duymayan en sade düzenleyici. Aynı zamanda betikle sürülebildiği için otomatik test edilebilir.
- `mv` farklı dosya sistemi için kopyala + sil: POSIX'in `mv`si de böyle yapar; dizin taşımayı yapmaz.
- Statik tamponlar: Ayırıcı yok; `StaticBuf` `.bss`te yer ayırır ve program yüklenirken sıfırlanır (yığın 256 KiB, büyük diziler oraya sığmaz).

## Nasıl doğrulandı (`tests/tools_test.py`, ext2 için ana makinede `e2fsck`/`debugfs`)

- `date` RTC'si ana makine saatiyle ±120 sn içinde; `touch` + `ls -l` bugünün tarihini gösterir (RAM ve ext2).
- `sort` (bayt/sayısal/ters/tekil), `sort | uniq -c`, `head`, `tail`, `tee`/`tee -a`, `cp` (dosya ve dizine), `mv` (yeniden adlandırma, dizine, var olanın üstüne, dizin taşıma, kendi altına taşıma hatası, `/tmp`→`/data` EXDEV yolu), `truncate` (kısaltma, uzatma, `K` eki; uzatılan bölüm sıfır).
- ext2: dizinler arası dosya taşıma, dizinin başka ebeveyne taşınması, var olanın üstüne `mv`, 434 KiB'lık dosyayı 1000'e kısaltıp 300 000'e uzatma, `ABCDEFGHIJ` → 4 → 11 bayt (toplam 266: kısaltılan kısım sıfırlanmış). QEMU kapandıktan sonra `e2fsck -fn` temiz (çıkış 0); `debugfs` ile taşınan dosyanın içeriği, `/x2`'nin `x1` içeriği, `/x1`'in yokluğu, `/tcc.copy`'nin 300 000 bayt olduğu (ilk 1000 bayt asıl dosyayla aynı, kalanı sıfır) doğrulandı.
- `ed` ile OS içinde C dosyası: `a … . w q` ile yazma (`w` doğru bayt sayısını basıyor), `tcc` ile derleme, çalıştırma (`merhaba ed 42`); ikinci oturumda `,n`, `3s/6 * 7/10 * 10/`, `3p`, `2i`, `$=`, `w` → yeniden derleme → `merhaba ed 100`; `2,3c` ile değiştirme → derleme → yeni çıktı; geçersiz adres hatası, kaydedilmemiş değişiklik uyarısı ve `Q`.
- `more`: 25 satırlık dosyada 20. satırdan sonra durur, Enter ile devam eder.
- Negatif kontrol: ext2 kısaltmada son bloğun kuyruğunu sıfırlama bilerek kapatılınca `sum /data/z` düştü (11 bayt toplamı 266 yerine eski veriyi içeriyordu); kod geri yüklendi.
- Regresyon: `shell_test`, `tcc_test`, `disk_test`, `signal_test`, `jobs_test`, `net_test`, `tcp_test`, `dhcp_test`, `sigh_test`, `jobctl_test`, `tools_test` ve kernel açılış testleri sırayla koşturuldu, hepsi geçti (çıkış kodu 0).

## Bilinen sınırlar

- Zaman: yalnızca UTC, RTC'den bir kez okunur (saat kayması düzeltilmez, saat dilimi yok). Zaman damgaları 32 bit (ext2), ctime ayrı tutulmaz. Dizinin mtime'ı ramfs'te değişir ama ext2'de ebeveyn dizin için güncellenmeyebilir (yalnızca yeni/yeniden adlandırılan düğümler için).
- `rename`: farklı dosya sistemleri `EXDEV`; hedef ve kaynak aynı düğümse (sert bağ yok) etkisiz; `renameat`/`renameat2` yok. ext2'de büyük dizinler doğrusal taranır.
- `ftruncate` ext2'de 4 GiB sınırı (32 bit boyut); boşalan dolaylı tablolar bırakılır.
- Araçlar: `cp` yalnızca dosya (`-r` yok), `sort` 256 KiB/8192 satır (fazlası atılır, uyarı verir), `tail` son 256 KiB, `ed` 128 KiB, `more` yalnızca dosya argümanıyla sayfalar (boru girdisinde klavye yok), `uniq`/`sort` yerel ayar bilmez (bayt sırası), `ls -l` izinleri sahte (`rwxr-xr-x`, sahip bilgisi yok).
- `ed`: düzenli ifade (regex) yok, `s` düz metin eşleşmesi ve ilk eşleşme; `e`, `f`, `r`, `m`, `t`, `j`, `u` (geri al) yok; adres aritmetiği (`.+1`, `/desen/`) yok.
- `fsync` bir yapılacak şey olmadığı için yalnızca tanımlayıcıyı doğrular (ext2 her değişikliği anında yazar; önbellek eklenirse gerçek bir `fsync` gerekir, bkz. madde E).
