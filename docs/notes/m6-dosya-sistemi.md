# M6 (ilk yarı): VFS, tar ve RAM dosya sistemi, dosya sistem çağrıları

Durum: Disk üzerinde kalıcı dosya sistemi (virtio-blk + ext2) henüz yapılmadı. Bu nottaki her şey bellek tabanlı.

## Ne yapıldı

- `src/vfs.rs`: `Filesystem` arayüzü (i-node numaralarıyla `lookup`, `stat`, `read`, `write`, `create`, `unlink`, `truncate`, `readdir`), bağlama tablosu, mutlak yol çözümleme (`.` ve `..` sözcüksel), `open`, `mkdir`, `unlink`, `stat`, `read_file`.
- `src/tarfs.rs` ve `src/initrd.rs`: Limine modülü `initrd.tar`'ın salt okunur görünümü, `/bin` altına bağlı.
- `src/ramfs.rs`: bellek içi, yazılabilir dosya sistemi. Kök (`/`) ve `/tmp` bu.
- `src/files.rs`: `Handle` arayüzü (dosya, konsol, ileride boru), süreç başına `FdTable` (`fork` tabloyu kopyalar, nesneler paylaşılır), `FileHandle` (ofset, `O_APPEND`, `lseek`), `Console`.
- `src/sysfile.rs`: `read`, `write`, `open`, `close`, `stat`, `fstat`, `lseek`, `dup2`, `mkdir`, `unlink`, `readdir` (özel).
- `src/process.rs`: `copy_to_user`, `copy_cstr_from_user`, `wait4`; programlar artık yolla (`/bin/hello`) yüklenir, `exec` açık dosya tanımlayıcılarını korur.
- Sistem çağrı numaraları Linux x86_64 ile hizalandı (`read`=0, `write`=1, `open`=2, `fork`=57, `execve`=59, `exit`=60, `wait4`=61, ...). Özel olanlar 400 ve üstü (`readdir`, `sleep`).

## Neden böyle

- Yol çözümleme sözcüksel: Önce yol `.`/`..`'den arındırılıp bileşenlere bölünür, sonra en uzun eşleşen bağlama noktası seçilir ve kalan bileşenler o dosya sisteminde adım adım aranır. Sembolik bağ yok, bu yüzden sözcüksel `..` doğru.
- Nesne tabanlı dosya tanımlayıcıları: `read`/`write` bir `Handle` üzerinden gider. Konsol, normal dosya ve ileride boru aynı sistem çağrısını paylaşır; `dup2` ile yönlendirme (`fstest` adım 7) bu sayede çalışıyor.
- `fork` sonrası ofset paylaşımı: Tablo kopyalanırken `Arc` klonlanır, yani ebeveyn ve çocuk aynı açık dosya nesnesini (aynı ofsetle) paylaşır. Unix'te de böyle.
- Dosya tanımlayıcıları kilit dışında bırakılır: Süreç çıkarken tablo kilit dışına alınıp düşürülür; bir nesnenin son referansı düşerken (ör. boru ucu) başka görevleri uyandırması gerekebileceği için scheduler kilidini tutarken yapılmaz.
- C dizgesi yolları: Linux uyumu için yollar NUL ile biten dizgeler. Çekirdek bunu sayfa sayfa güvenle okur (en çok 256 bayt).

## Nasıl doğrulandı (QEMU'da, `fstest` süreci)

- `/bin/hello` açılıp ELF sihirli baytları okundu, boyut ve tür doğrulandı.
- `/tmp/a.txt` oluşturuldu, yazıldı, `lseek` ile başa dönülüp okundu; `SEEK_END` ile sondan okuma; dosya sonunda 0 bayt; `O_APPEND` ile ekleme ve boyut 22.
- `mkdir` (ikinci kez `EEXIST`), dizin içinde dosya, `readdir` ile `/tmp` (2 giriş) ve `/bin` (>=5 giriş, `hello`, `fstest` var) listelendi.
- `unlink`: boş olmayan dizin `ENOTEMPTY`, sonra dosya ve dizin silindi, silinen yol `ENOENT`.
- Salt okunur ve dizin kuralları: `/bin/hello`'ya yazma `EROFS`, `/bin/yeni` oluşturma `EROFS`, dizini yazma için açma `EISDIR`, dosyanın "altında" yol açma hata.
- `dup2`: çocuk stdout'u dosyaya yönlendirdi, ebeveyn dosyadan tam olarak `yonlendirildi\n` okudu.
- Geçersiz fd'de `read`/`close` hata döndürdü.
- Tüm süreçler bitince boş frame ve canlı görev sayıları başlangıçla aynı.

## Bilinen sınırlar

- Kalıcı depolama yok (disk sürücüsü ve ext2 yapılacak).
- Çalışma dizini (`chdir`/`getcwd`) ve göreli yollar yok; yalnızca mutlak yollar.
- Dosya izinleri, sahiplik, zaman damgaları ve sembolik/sert bağlar yok.
- `stat` yapısı Linux'unkinden farklı (yalnızca boyut ve tür); libc portunda (M8) bir uyum katmanı gerekecek.
- RAM dosya sistemi i-node'ları silinse bile numaralar yeniden kullanılmıyor (dizi büyümeye devam eder).
