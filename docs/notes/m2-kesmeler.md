# M2: GDT, TSS, IDT, istisnalar ve kesmeler

## Ne yapıldı

- `src/gdt.rs`: Kendi GDT'miz (boş, kernel kod/veri, kullanıcı veri/kod, TSS) ve TSS. CS `retfq` ile, DS/ES/SS doğrudan, TSS `ltr` ile yüklenir.
- `src/idt.rs`: 256 girişlik IDT. 0-47 arası vektörler için assembly stub'ları (`global_asm!`), ortak giriş `isr_common`, Rust'taki `interrupt_handler`.
- `src/pic.rs`: İki 8259 PIC'i vektör 32-47'ye taşır, yalnızca IRQ0 ve IRQ1'i açar. `end_of_interrupt` ile EOI gönderir.
- `src/pit.rs`: PIT kanal 0'ı 100 Hz'de çalıştırır, tick sayar.
- `src/cpu.rs`, `src/port.rs`: `cli`/`sti`/`hlt`/CR2 okuma, port I/O.
- `src/sync.rs`: Spinlock artık kesme güvenli: kilit tutulurken kesmeler kapatılır, bırakılınca eski durumuna döner.

## Neden böyle

- Kendi GDT'miz: Limine bir GDT kurar ama bunun düzenine güvenemeyiz ve ileride kullanıcı alanı (M5) için kullanıcı segmentleri ile TSS gerekir. Sıra, `SYSCALL`/`SYSRET`'in beklediği düzene göre seçildi (kernel kod 0x08, kernel veri 0x10, kullanıcı veri 0x18, kullanıcı kod 0x20).
- TSS ve IST: Double fault, çoğu zaman bozuk bir yığından kaynaklanır. Bozuk yığında double fault işleyicisi de çalışamazsa CPU triple fault ile sıfırlanır. TSS'teki IST1 ile double fault işleyicisine ayrı, sağlam bir yığın veririz.
- Assembly stub'ları: Rust'ın `extern "x86-interrupt"` çağrı kuralı kararsız (nightly). Stable'da kalmak için her vektörde yığını aynı düzene getirip (hata kodu yoksa sahte 0 iterek) tüm yazmaçları kaydeden ve ortak bir Rust fonksiyonunu çağıran küçük stub'lar yazdık. Yığın düzeni `InterruptFrame` yapısıyla birebir eşleşmeli.
- Yığın hizalaması: CPU 16 bayta hizalı yığınla girer; iterken bir hata kodu, vektör numarası ve 15 yazmaç ekleyince `call` anında yığın yine 16'ya hizalı kalır (SysV ABI bunu ister).
- PIC'in taşınması: Varsayılan olarak IRQ'lar 8-15'e bağlıdır ve işlemci istisnalarıyla çakışır. Bu yüzden 32'ye taşıyoruz. APIC'e geçmek (çok çekirdek) kapsam dışı, PIC yeterli.
- Kesme güvenli spinlock: `println!` hem normal kodda hem de kesme işleyicisinde kullanılıyor. Normal kod seri kilidini tutarken timer kesmesi gelip aynı kilidi isterse tek çekirdekte sonsuza kadar beklerdi. Kilit tutulurken kesmeleri kapatmak bunu önler.

## Nasıl doğrulandı (QEMU'da)

- Açılışta `int3`: handler çalışıp `BREAKPOINT rip=...` yazdı, sonra kod kaldığı yerden devam etti.
- Timer: 100 tick sonra "1 saniye" mesajı basılıyor (açılış kendi kendine testi, kalıcı). Geçici bir sayaçla saniyelerin düzenli aktığı da görüldü.
- Klavye: QEMU monitöründen `sendkey a` / `sendkey b` gönderildi; `tus: 0x1e` ve `tus: 0x30` basıldı (scancode set 1).
- Page fault: Eşlenmemiş `0xffffc00000000000` adresi okununca `PAGE FAULT adres=0xffffc00000000000 error_code=0x0` basıldı (CR2 doğru).
- Double fault: IDT'deki page fault girişi geçici olarak silinip aynı okuma yapıldı; page fault, yok olan handler yüzünden double fault'a döndü ve `DOUBLE FAULT` işleyicisi çalıştı. İşleyicinin çalıştığı frame adresi IST yığını içindeydi (`0xffffffff8000bfe0`, yığın `0xffffffff80007090`-`0xffffffff8000c090`), faulting kodun yığını ise Limine'in yığınıydı (`0xffff80000bbcafb0`).
- Geçici test kodları sonra kaldırıldı.

## Dikkat

- Klavye işleyicisi ham scancode basıyor. Gerçek klavye sürücüsü ve TTY M7'de.
- Hâlâ Limine'in yığınını kullanıyoruz. Kernel'in kendi yığını ve guard page, M3'te bellek yönetimiyle birlikte.
- Çoklu çekirdek yok: spinlock yalnızca kesmelere karşı korur, başka CPU'ya karşı doğrulanmadı.
