# Rust OS: yol haritası

Niyet: `intent/rust-os.md`. Hedef: x86_64, QEMU, Rust, Unix benzeri, sıfırdan.

Süre tahminleri haftada ~5 saat varsayımıyla ve kabadır. M0-M5 için makul, M8-M9 için belirsizlik büyük. Yanlış çıkarsa tahmini düzeltiriz, planı değil.

## Çalışma düzeni

Her adımda aynı döngü:

1. Kavramı kısa anlatırım (ne, neden, hangi donanım/CPU özelliği).
2. Küçük bir görev veririm, kodu sen yazarsın.
3. QEMU'da çalıştırır, çıktıya bakarız. Çalışmıyorsa GDB ile birlikte debug ederiz.
4. Bitti ölçütü sağlanınca kutuyu işaretleriz ve sonraki adıma geçeriz.

Takıldığında kodu ben yazabilirim, ama ancak sen istersen. Aksi halde ipucu veririm.

## Başlangıç kararları (M0'da netleşecek)

| Karar | Önerim | Neden |
|---|---|---|
| Bootloader | Limine | Long mode geçişini, bellek haritasını ve framebuffer'ı hazır verir; ilk haftalarda gerçek mod ve BIOS ile boğuşmazsın. Boot'un kendisini sonra istersen ayrı öğreniriz. |
| Toolchain | Stable Rust + `x86_64-unknown-none` target'ı | `core` hazır gelir, nightly ve `build-std` gerekmeyebilir. Doğrulanmadı, M0'da denenecek. Olmazsa nightly'ye döneriz. |
| İlk çıktı | Seri port (QEMU `-serial stdio`) | Ekran sürücüsü yazmadan log alırsın; debug için en rahat kanal. |
| Çekirdek türü | Monolitik | Unix benzeri hedef ve öğrenme için en az dolambaçlı yol. |

Makinede durum (2026-11-04): `rustc`/`cargo` 1.99.1 stable, `qemu-system-x86_64` 11.1.2, `gdb`, `xorriso`, Limine 12.9.4 ve `edk2-ovmf` kurulu. `x86_64-unknown-none` target'ı `rustup target add` ile eklendi. Stable ile derleme çalıştı, nightly gerekmedi (toolchain kararı doğrulandı).

## Kilometre taşları

### M0: Ortam ve iskelet (~1 hafta)
- [x] Target ve Limine kurulumu, `cargo build` ile kernel ELF'i çıkıyor
- [x] `./run.sh` ile QEMU açılıyor (`./run.sh debug` GDB için :1234'te bekler)
- Bitti ölçütü: QEMU açılıyor ve Limine kernel'i yüklüyor. Sağlandı (2026-11-04), kernel seri porta "merhaba kernel" yazdı.
- Öğrenilen: `no_std`, `no_main`, linker script, ELF, boot protokolü.
- Not: Rust'ın `x86_64-unknown-none` target'ı varsayılan olarak PIE (ET_DYN) üretir ve Limine bunu reddeder (`PT_DYNAMIC segment missing`). `-C relocation-model=static` ile ET_EXEC üretilince çözüldü (`.cargo/config.toml`).

### M1: Boot ve seri çıktı (~1-2 hafta)
- [x] `_start` giriş noktası, panic handler (M0'da en basit hâliyle yazıldı)
- [x] 16550 seri port sürücüsü (başlatma, "gönderici hazır" kontrolü), `println!` benzeri makro
- Bitti ölçütü: Terminalde "merhaba kernel" yazısı çıkıyor; kasıtlı `panic!` mesaj ve konumu basıyor. Sağlandı (2026-11-04), ayrıntı: `notes/m1-seri-port.md`.
- Öğrenilen: Port I/O, `unsafe` sınırı, `core::fmt`, spinlock.

### M2: İstisnalar ve kesmeler (~2-3 hafta)
- [x] GDT, TSS, IDT
- [x] Breakpoint ve double fault handler (ayrı stack ile)
- [x] Zamanlayıcı kesmesi (PIT, PIC üzerinden), klavye kesmesi
- Bitti ölçütü: `int3` yakalanıp loglanıyor; kasıtlı page fault double fault'a düşmeden anlamlı hata veriyor; timer tick'leri sayılıyor. Sağlandı (2026-11-04), ayrıntı: `notes/m2-kesmeler.md`. Not: Timer için PIT seçildi, LAPIC değil (APIC çoklu çekirdekle birlikte gerekirse sonra).
- Öğrenilen: Privilege seviyeleri, interrupt stack, APIC/PIC, EOI.

### M3: Bellek yönetimi (~4-6 hafta, ilk büyük duvar)
- [x] Bootloader bellek haritasını okuma, fiziksel frame allocator
- [x] 4 seviyeli page table'ları anlama ve değiştirme (map/unmap)
- [x] Kernel heap, `GlobalAlloc`, `Box`/`Vec` kullanabilme
- Bitti ölçütü: Kernel içinde `Vec` büyütülüp küçültülüyor, bellek sızıntısı olmadan binlerce kez tahsis/serbest bırakma testi geçiyor. Sağlandı (2026-11-04), ayrıntı: `notes/m3-bellek.md`. Not: `limine` 0.6.5 nightly gerektirdiği için 0.5.0 kullanıldı.
- Öğrenilen: Sanal bellek, TLB, allocator tasarımı.

### M4: Görevler ve zamanlayıcı (~3-4 hafta)
- [x] Kernel thread'leri, context switch (assembly)
- [x] Preemptive round-robin scheduler (timer kesmesiyle)
- Bitti ölçütü: İki thread aynı anda ayrı satırlar basıyor ve birbirini bloklamıyor. Sağlandı (2026-11-04): iki yoğunluk döngüsü birlikte ilerledi, `sleep`/`exit` ve yığın geri kazanımı test edildi; ayrıntı: `notes/m4-gorevler.md`.
- Öğrenilen: Register kaydetme, stack'ler, senkronizasyon ilkelleri.

### M5: Kullanıcı alanı ve sistem çağrıları (~6-10 hafta)
- [x] Ring 3'e geçiş, kullanıcı için ayrı adres alanı
- [x] `syscall`/`sysret`, syscall tablosu
- [x] ELF yükleyici, `exit`, `write`, sonra `fork`/`exec`/`wait`
- Bitti ölçütü: Kernel dışında, ayrı derlenmiş bir ELF programı yüklenip çalışıyor, `write` ile yazı basıp `exit` ile dönüyor; bozuk bir kullanıcı programı (null deref) kernel'i çökertmiyor, sadece kendisi öldürülüyor. Sağlandı (2026-11-04), ayrıntı: `notes/m5-kullanici-alani.md`. Programlar `user/` altında, `run.sh` onları `initrd.tar` olarak Limine modülüne koyar (M6'daki initrd işinin ilk yarısı bu yüzden M5'te yapıldı).
- Öğrenilen: Koruma, syscall ABI, süreç yaşam döngüsü.

### M6: Dosya sistemi (~4-6 hafta)
- [x] VFS soyutlaması
- [x] Önyükleme dosyaları için initrd (tar) ve bellek içi dosya sistemi
- [ ] Blok aygıtı (virtio-blk) ve basit bir diskli dosya sistemi (ext2 salt okunur başlayıp yazmaya genişletilebilir) — yapılmadı, M8 sonrasına ertelendi
- Bitti ölçütü: Kullanıcı programı `open`/`read`/`write`/`close` ile dosyalara erişiyor; yazılan veri QEMU yeniden başlatılınca disk imajında duruyor. Kısmen sağlandı (2026-11-04): dosya erişimi çalışıyor (`fstest`), ama veri yalnızca bellekte; kalıcılık için disk sürücüsü eksik. Ayrıntı: `notes/m6-dosya-sistemi.md`.

### M7: Terminal ve shell (~3-4 hafta)
- [x] Klavye sürücüsü, TTY ve satır düzenleme
- [x] Pipe, dosya tanımlayıcıları, `dup2`
- [x] Kendi yazdığın shell: komut çalıştırma, yönlendirme, pipe
- Bitti ölçütü: Shell açılıyor; `ls | grep x > out.txt` benzeri bir komut çalışıyor (komutlar senin yazdığın basit programlar olabilir). Sağlandı (2026-11-04): `tests/shell_test.py` 20/20 geçti; ayrıntı: `notes/m7-terminal.md`. Etkileşim seri port üzerinden (`./run.sh` terminalinde yazılır).

### M8: libc portu ve dış programlar (~8-16 hafta, belirsiz)
- [x] Bir C kütüphanesi seçimi ve port: musl seçildi. Kernel tarafı Linux sistem çağrı uyumluluğu sağlıyor, musl'a dokunmadan statik derlenip çalışıyor (port = kernel'e uyumluluk katmanı).
- [x] Gereken syscall'lar: `mmap`/`brk`, `fstat`, `getcwd`, zaman, vb.
- [x] Statik derlenmiş bir C programı (önce "hello", sonra `busybox` benzeri) senin OS'unda çalışıyor — "hello" ve kapsamlı bir sistem testi (`c-sys`) çalışıyor; `busybox` denenmedi, bunun yerine M9'da `tcc` hedeflendi.
- Bitti ölçütü: Ana makinede derlenmiş statik bir `busybox` (ya da benzeri) ikilisini disk imajına koyup shell'inden çalıştırabiliyorsun. Sağlandı (2026-11-04), `busybox` yerine host'ta musl ile derlenmiş statik C programları (`c-hello`, `c-sys`) initrd'den kabuktan çalışıyor; ayrıntı: `notes/m8-libc.md`. Dinamik bağlama yok.
- Not: "İndirip çalıştırmak" bu aşamada ancak statik ikililer için gerçekçi. Dinamik bağlama ayrı, daha geniş bir iş.

### M9: Derleyici ve kendi programını derleme (~8-16 hafta, belirsiz)
- [x] Küçük bir derleyici (`tcc` ilk aday) senin OS'unda çalışıyor
- [x] Yeterli bellek yönetimi, dosya sistemi ve süreç desteği (M8'deki eksikler burada ortaya çıkar)
- Bitti ölçütü: OS içinde bir C dosyası yazıp `tcc` ile derleyip çalıştırabiliyorsun. Sağlandı (2026-11-04): `tests/tcc_test.py` 13/13; kabukta `echo` ile yazılan ve hazır C kaynakları derlenip çalıştı. Ayrıntı: `notes/m9-derleyici.md`. Not: Dosyalar bellekte, yeniden başlatmada kaybolur.
- Not: Rust derleyicisini OS içinde çalıştırmak bu planın dışında; çok daha ağır bir hedef.

## Toplam beklenti

Kabaca 40-70 hafta (haftada ~5 saatle). M5 ve M8 en çok sürpriz çıkaran yerler. Her taşın sonunda planı gerçek hıza göre güncelleriz.

## Kaynaklar (hafızadan, adresler doğrulanmadı)

- Philipp Oppermann, "Writing an OS in Rust" (blog_os): M1-M4 için en iyi eşlik. Not: kendi bootloader'ına dayanır, biz Limine kullanacağız, o yüzden uyarlama gerekir.
- OSDev Wiki: donanım ayrıntıları için başvuru kaynağı.
- xv6 (MIT): küçük bir Unix'in düzenini görmek için; M5-M7'de okumak çok işine yarar.
- Redox OS ve relibc: Rust'ta Unix benzeri bir OS'un gerçek örneği, M8'de bakılır.

Bu kaynakları kullanmadan önce güncel olup olmadıklarını kontrol edeceğiz.
