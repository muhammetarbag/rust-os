# Copy-on-write `fork`

## Ne yapıldı

- `src/pmm.rs`: Çerçeve başına paylaşım sayacı (`shares`, u16): "ilk sahibin ötesindeki ek sahip" sayısı. Bit eşlemin hemen ardına, aynı bölgeye konur. `share_frame` sayacı artırır; `free_frame` ek sahip varsa yalnızca sayacı azaltır, son sahip bırakınca çerçeve gerçekten boşalır. Böylece mevcut tüm serbest bırakma yolları (süreç çıkışı, `munmap`, `brk` küçülmesi) kendiliğinden COW'a duyarlı oldu.
- `src/vmm.rs`: Sayfa tablosunda işletim sistemine ayrılmış bit 9, `COPY_ON_WRITE`. `duplicate` artık veri çerçevelerini kopyalamaz: sayfa tablolarını yeniden kurar, yazılabilir sayfaları hem ebeveynde hem çocukta salt okunur + COW yapar ve çerçeveyi paylaşır (ebeveynin TLB'si boşaltılır). `break_copy_on_write` çerçeve paylaşılıyorsa kopyalar, değilse yazma iznini geri verir.
- `src/idt.rs`: Ring 3'te "sayfa mevcut + yazma" sayfa hatası (hata kodu bit 0 ve 1) COW sayfasıysa kopyalanıp komut yeniden denenir; değilse süreç eskisi gibi sonlandırılır.
- `src/process.rs`: Kernel, kullanıcı belleğine HHDM üzerinden doğrudan çerçeveye yazdığı için (`read` gibi çağrılar) paylaşılan sayfaya yazmadan önce kopyayı kendisi alır (`for_each_chunk`).
- `SYS_MEMINFO` (403, bu OS'a özgü): boş çerçeve sayısı; testler için.
- `user/src/bin/cowtest.rs`: kernel açılış testi.

## Neden böyle

- Sayaç "ek sahip" tutar (0 = tek sahip): Yeni ayrılan çerçeve sıfırlı başlar, ayrıca başlatma gerekmez; `free_frame`'in tek değişikliği tek bir `if` oldu.
- Salt okunur sayfalar (kod, `rodata`) COW işaretlenmez, yalnızca paylaşılır: hiç yazılmayacakları için sayfa hatasına gerek yok.
- COW bitini sayfa tablosunda tutmak, "bu sayfa neden salt okunur?" sorusunu cevaplar: `mprotect` ile bilerek salt okunur yapılmış bir sayfayla fork sonrası COW sayfası ayırt edilir. (Sınır: COW'lu bir sayfa `mprotect` ile salt okunur yapılırsa COW biti korunur ve yazma sayfa hatası kopyalayıp izni verir; bu bir koruma deliği, aşağıda.)
- Çocuk çıkınca ebeveynin sayfası "COW ama tek sahip": ebeveyn yazarsa çerçeve harcanmaz, yalnızca yazma izni döner (sayfa hatası maliyeti kalır).
- Kernel yazmaları: Hata işleyicisi yalnızca ring 3'ten gelen yazmaları görür. Kernel, `copy_to_user` ile HHDM üzerinden yazarken sayfa hatası oluşmaz ama paylaşılan çerçeve bozulurdu; bu yüzden orada açıkça kırıyoruz.

## Nasıl doğrulandı

- `cowtest` (15 adım, kernel açılış testi): 2 MiB'lik `.bss` ile `fork` 8 çerçeve harcıyor (derin kopya en az 512 harcardı); çocuk bir sayfaya yazınca tam 1 çerçeve harcanıyor, aynı büyük diziden salt okuma harcamıyor; çocuğun yazması ebeveynin değerini etkilemiyor; çocuk çıkınca ebeveyn sayfalarına yazmak 0 çerçeve harcıyor; üç yönlü paylaşım (ebeveyn + iki kardeş aynı sayfayı farklı yazıyor, biri hiç yazmadan eski değeri görüyor); `read` syscall'ının COW yığın sayfasına ve doğrudan paylaşılan `.bss` sayfasına yazması ebeveyni bozmuyor.
- Süreçler bitince frame ve görev sayıları başlangıçla birebir aynı (paylaşım sayaçları doğru azalıyor).
- Negatif kontrol: COW hata işleyicisi geçici kapatılınca süreçler yığın sayfasına yazarken sayfa hatasıyla öldü ve test başarısız oldu.
- `shell_test`, `tcc_test` (derleyici fork/exec yoğun kullanır), `signal_test`, `jobs_test`, `disk_test` regresyonsuz geçti.

## Bilinen sınırlar

- COW'lu bir sayfa `mprotect(PROT_READ)` ile salt okunur yapılırsa COW biti kalır ve sonraki yazma sayfa hatası kopyalayıp yazma izni verir (koruma atlanır). Gerçek sistemler bu bilgiyi ayrıca tutar.
- Kernel'in kendi sayfa tabloları ve görev yığınları kopyalanıyor (yalnızca kullanıcı veri çerçeveleri paylaşılır).
- `fork` sonrası ilk yığın yazmaları hemen sayfa hatası + kopya doğurur (birkaç sayfa); `vfork`/`posix_spawn` ayrı bir optimizasyon olurdu.
- Paylaşım sayacı u16: tek çerçeve 65 535'ten fazla sahibe sahip olamaz (aşılırsa panic eder).
- Büyük sayfa (2 MiB/1 GiB) kullanıcı eşlemesi yok; COW yalnızca 4 KiB sayfalarda.
