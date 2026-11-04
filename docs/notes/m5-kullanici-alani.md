# M5: kullanıcı alanı ve sistem çağrıları

## Ne yapıldı

- `src/vmm.rs`: `AddressSpace` (süreç başına PML4). Üst yarı (kernel) tüm adres alanlarında paylaşılır, alt yarı (kullanıcı) her süreçte ayrıdır. `new`, `map`, `unmap`, `lookup`, `duplicate` (fork için derin kopya), `destroy`.
- `src/syscall.rs`: `SYSCALL`/`SYSRET` kurulumu (MSR'lar), giriş/çıkış assembly'si ve `syscall_dispatch`. Sistem çağrıları: `write`, `exit`, `getpid`, `fork`, `exec`, `wait`, `sleep`.
- `src/elf.rs`: ET_EXEC x86_64 ELF yükleyici (PT_LOAD segmentleri sayfa sayfa eşlenir).
- `src/initrd.rs` ve `boot.rs`: Limine modülü olarak yüklenen `initrd.tar` (ustar) içinde isimle program bulma.
- `src/process.rs`: süreç oluşturma, `fork`, `exec`, `wait`, kullanıcı belleğinden güvenli okuma, ring 3 hatasında süreci sonlandırma.
- `src/scheduler.rs`: süreç görevleri, zombi durumu, `wait` için `Blocked`, boşta (idle) görevi, görev değişiminde CR3 ve kernel yığını geçişi.
- `src/gdt.rs`: TSS `rsp0` ayarı (ring 3'ten kesmeyle dönüşte kullanılacak kernel yığını).
- `user/`: ayrı bir Cargo projesi. `userland` kütüphanesi (syscall sarmalayıcıları, `println!`) ve programlar: `hello`, `crash`, `privileged`, `badptr`, `forktest`. `run.sh` hepsini derleyip `initrd.tar` yapar.

## Neden böyle

- Adres alanı bölünmesi: PML4'ün üst 256 girişini her süreç kernel'den kopyalar (aynı alt tablolara işaret eder), böylece sistem çağrısında veya kesmede adres alanı değiştirmeden kernel koduna ve verisine erişilir. Sınırlama: kernel yarısında sonradan yeni bir PML4 girişi oluşursa mevcut süreçler görmez. Bu yüzden kernel haritaları (heap vb.) süreçlerden önce kuruluyor.
- `SYSCALL` ile yığın geçişi: `SYSCALL` yığını değiştirmez; kullanıcının `rsp`'si bir statiğe kaydedilip görevin kernel yığınına geçilir. Tek çekirdek ve giriş sırasında kesmeler kapalı (`SFMASK`) olduğundan iki statik yeterli. Çok çekirdekte bu per-CPU veriye (`swapgs`) dönüşmeli.
- `STAR` MSR değeri: SYSCALL'da CS = 0x08, SS = 0x10; SYSRET'te CS = `STAR[63:48] + 16` = 0x20|3, SS = `STAR[63:48] + 8` = 0x18|3. M2'de GDT'yi bu düzene göre (kernel kod, kernel veri, kullanıcı veri, kullanıcı kod) kurmuştuk.
- Tek çıkış yolu: `syscall_exit_path` yazmaç çerçevesini geri yükleyip `sysretq` yapar. Yeni süreç, `fork` çocuğu ve normal syscall dönüşü hep buradan çıkar. Yeni bir süreç için kernel yığınına sahte bir `SyscallFrame` hazırlanır ve scheduler ilk kez o göreve geçtiğinde `ret` doğrudan bu yola düşer. `exec` de aynı çerçeveyi yeni programın başlangıcına yönlendirir.
- Syscall içinde kesmeler açık: `syscall_dispatch` başında `sti` yapar; bir sistem çağrısı uzun sürerse veya `sleep`/`wait` ile bloklanırsa zamanlayıcı yine devreye girer.
- Kullanıcı işaretçileri: Kernel hiçbir zaman kullanıcı adresine doğrudan dokunmaz. `copy_from_user` her sayfayı çağıran sürecin sayfa tablosunda arar, kullanıcı erişimine açık mı bakar ve HHDM üzerinden okur. Taşan uzunluk, kernel adresi ve eşlenmemiş adresler `EFAULT` döndürür.
- Hata izolasyonu: Ring 3'te bir CPU istisnası (CS'nin RPL'si 3) olursa kernel panic etmez; süreç `128 + vektör` koduyla sonlandırılır.
- Süreç yaşam döngüsü: Çıkışta adres alanı yok edilir (önce kernel adres alanına geçilir), çocuklar sahipsiz bırakılır, çıkış kodu zombi olarak saklanır ve bekleyen ebeveyn uyandırılır. Ebeveyni olmayan süreç doğrudan `Dead` olur. `wait` kodu alınca zombiyi `Dead` yapar, yığını bir sonraki zamanlama turunda serbest kalır.
- Boşta (idle) görevi: Artık açılış görevi de bloklanabilir (`wait` ile bekliyor). Her zaman çalıştırılabilir bir görev olsun diye `hlt` döngüsü yapan bir idle görevi var; scheduler boşta olmayan görevleri öncelikli seçer.

## Nasıl doğrulandı (QEMU'da)

- `hello`: ring 3'te çalıştı, `write` ile yazdı, `exit(0)` döndü.
- `crash`: null işaretçi okudu, `sayfa hatasi adres=0x0` ile sonlandırıldı (çıkış kodu 142 = 128+14), kernel ayakta kaldı.
- `privileged`: `cli` çalıştırmaya çalıştı, `istisna 13` (genel koruma hatası) ile sonlandırıldı (141).
- `badptr`: eşlenmemiş adres, kernel adresi ve taşan uzunluk `EFAULT` (-14), geçersiz fd `EBADF` (-9) döndü.
- `forktest`: `fork` ile çocuk `VALUE`'yu 99 yaptı, ebeveynin değeri 1 kaldı (adres alanları ayrı); `wait` çıkış kodunu (7) döndürdü; ikinci `wait` `ECHILD` verdi; `exec("hello")` çalıştı ve aynı pid ile `hello` çıktısı alındı.
- Sızıntı kontrolü: 7 süreç yaşayıp bittikten sonra boş frame sayısı, heap boş bayt/blok sayısı ve canlı görev sayısı başlangıçla aynı.
- Negatif kontrol: `destroy` içindeki PML4 `free_frame` çağrısını geçici olarak kapatınca test `50822` yerine `50815` (7 süreç = 7 sızan frame) ile başarısız oldu; geri alınca geçti.
- İlk denemede `wait` çocuğu ikinci kez beklerken sonsuza dek takıldı: toplanan zombi `Dead` olsa da `parent` bağı kopmadığı için hâlâ çocuk sayılıyordu. Toplarken `parent = None` yapılarak düzeltildi.

## Bilinen sınırlar

- `fork` tüm sayfaları kopyalar (copy-on-write yok). Büyük programlar için yavaş ve bellek yiyici.
- `exec` argüman/ortam değişkeni geçirmiyor.
- Zombi görevlerin kernel yığını (64 KiB) ebeveyn `wait` edene kadar tutuluyor; hiç `wait` etmeyen bir ebeveyn bellek sızdırır.
- Ana kernel yığını ve kullanıcı yığını için guard page yok; kullanıcı yığını sabit 64 KiB.
- `SYSRET` yolunda RCX'in kanonik olması CPU'da #GP'ye yol açabilir; yükleyici giriş noktasını `[0x1000, USER_TOP)` aralığına zorlayarak bunu önlüyor, ama `exec`/`fork` dışında kullanıcı kontrollü bir RIP yok.
- Çok çekirdek yok.
