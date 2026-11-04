# M8: musl libc ile C programları

## Ne yapıldı

- `tools/build-musl.sh`: musl 1.2.5'i kaynaktan indirip statik derler ve `third_party/musl`'e kurar (git'e girmez, betik tekrar üretir). Kaynak geçici bir dizinde açılır ve silinir.
- `user/c/*.c`: C test programları. `run.sh` bunları `musl-gcc -static` ile derleyip initrd'ye `c-<ad>` adıyla koyar (`c-hello`, `c-sys`).
- `src/linux.rs`: Linux x86_64 sistem çağrı uyumluluk katmanı. Ana tabloda olmayan çağrılar buraya düşer.
  - Bellek: `brk`, `mmap` (yalnızca anonim), `munmap`, `mprotect`, `mremap` (ENOMEM → musl kopyalayarak büyütür).
  - Süreç: `arch_prctl` (FS tabanı = TLS), `set_tid_address`, `exit_group`, `clone` (yalnızca `fork` biçimi: bayraklar sadece SIGCHLD), `vfork`.
  - G/Ç: `readv`, `writev`, `ioctl` (TCGETS, TIOCGWINSZ: konsol terminal sayılır), `fcntl`, `dup`, `dup3`, `pipe2`, `openat`, `newfstatat`, `lstat`, `access`, `getdents64`.
  - Diğer: `uname`, `clock_gettime`, `gettimeofday`, `time`, `nanosleep`, `getrandom`, kimlik çağrıları (hep 0), sinyal çağrıları (`rt_sigaction`, `rt_sigprocmask`, `sigaltstack`) başarı döndürür ama hiçbir şey yapmaz.
- `src/fpu.rs`: SSE'yi açar (CR0.EM temiz, CR4.OSFXSR/OSXMMEXCPT) ve her görev için `fxsave`/`fxrstor` ile x87/SSE durumunu saklar. gcc'nin ürettiği kod xmm yazmaçlarını kullanır.
- `stat` artık Linux `struct stat` (144 bayt) düzeninde; konsol karakter aygıtı, boru FIFO olarak görünür. Kullanıcı kütüphanesindeki `Stat` buna uyarlandı.
- Süreç başına bellek durumu (`UserMemory`: `brk`, `mmap` imleci, FS tabanı) `fork` ile kopyalanır, `exec` ile sıfırlanır; her bağlam değişiminde FS tabanı yazılır.
- Yığın: 64 sayfa (256 KiB). Başlangıç yığınına `auxv` olarak `AT_PAGESZ` ve `AT_RANDOM` konur.

## Neden böyle

- Ölçerek ilerlendi: Host'ta `gdb` ile `catch syscall` kullanarak `hello.c`'nin yaptığı çağrılar sayıldı (`mmap`, `munmap`, `brk`, `arch_prctl`, `ioctl`, `writev`, `set_tid_address`, `exit_group`). Sonra daha kapsamlı `c-sys.c` ile çağrı kümesi genişletildi.
- Linux numaralarını seçmek (M6'da yapılmıştı), libc'ye dokunmadan çalıştırmayı sağladı: musl'un `fork`'u `clone(SIGCHLD)`, `opendir`'i `getdents64`, `stat`'ı `newfstatat` çağırır.
- FPU durumu görev başına zorunlu: iki C süreci aynı anda xmm yazmaçlarını kullanırsa, zamanlayıcı kesmesi birinin değerini diğerine sızdırır.
- Anonim `mmap` yeterli: musl `malloc`'u büyük blokları `mmap` ile, küçükleri `brk` ile alır. Dosya destekli `mmap` `ENODEV` döner.

## Nasıl doğrulandı

- Kernel açılış testi: `c-hello` (printf, 300 KB malloc, kayan nokta, `argv`) ve `c-sys` çalıştırıldı; `c-sys` şunları kendi içinde denetliyor: stdio ile dosya yazma/okuma (`fopen`, `fprintf`, `fgets`, `sscanf`), `stat` (dosya boyutu 17, dizin, `ENOENT`), `opendir`/`readdir` (`/bin` içinde `c-sys`'i buluyor), `chdir`/`getcwd`, `qsort`, `snprintf`, `strtol`, 5 MiB `malloc` + `realloc`, `pipe` + `fork` + `dup2` + `execl("/bin/echo")` (C'den Rust programı çalıştırıp çıktısını borudan okuyor), `waitpid` ve çıkış kodu 9.
- Süreçler bitince boş frame sayısı ve canlı görev sayısı başlangıçla aynı (mmap/brk belleği ve yığınlar geri döndü).
- Kabuktan: `c-hello bir iki`, `c-hello | grep musl | wc` (1 3 21), `c-sys` (`tests/shell_test.py` 23/23).
- Ayrı bir hata bulundu ve düzeltildi: Heap allocator'ı 16 bayt hizalı bir istekte, blok başı hizasızsa ve öndeki boşluk 8 bayt kalıyorsa (minimum blok 16) bloğu atlıyordu; tüm boş bloklar bu durumdayken 2 MiB boş heap'te bile 512 baytlık allocation `memory allocation failed` ile düşüyordu. Başlangıç adresini ilerleterek öndeki artığı 0 ya da en az 16 bayt yapacak şekilde düzeltildi.

## Bilinen sınırlar

- Dosya destekli `mmap`, sinyaller (yalnızca kabul edilir, teslim edilmez), iş parçacıkları (`clone` ile `CLONE_VM` vb.), `posix_spawn`, dinamik bağlama (yalnızca statik ELF), `ftruncate`, `rename` yok.
- `getrandom` ve `AT_RANDOM` güvenlik amaçlı değil (zamanlayıcı sayacından türer).
- Kimlik, izin ve zaman damgaları sahte (hep root, dosya zamanları 0).
- `fork` hâlâ tüm sayfaları kopyalar (copy-on-write yok); 5 MiB malloc yapan bir süreç çatallanırsa 5 MiB daha harcanır.
- busybox gibi büyük bir gerçek dünya programı denenmedi; bunun yerine M9'da `tcc` hedeflendi.
