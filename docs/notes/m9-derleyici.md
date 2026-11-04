# M9: OS içinde C derleyicisi (tcc)

## Ne yapıldı

- `tools/build-tcc.sh`: Tiny C Compiler'ı (tcc, `mob` dalı) kaynaktan indirip musl ile statik derler. Çalışma zamanı yolları OS içindeki yerleşime göre ayarlı: `{B}/include:/usr/include` (başlıklar), `{B}:/usr/lib` (kütüphaneler), `/usr/lib` (crt dosyaları), `tccdir=/usr/lib/tcc`. Ürün `third_party/tcc-root`'a kurulur (git'e girmez).
- Kök dosya sistemi artık hiyerarşik bir tar (`src/tarfs.rs`): `/bin` (tüm programlar + `tcc`), `/usr/include` (musl başlıkları), `/usr/lib` (musl `libc.a`, `crt1.o`, `crti.o`, `crtn.o`, `tcc/libtcc1.a`, `tcc/include`), `/usr/share/src` (örnek C kaynakları), `/tmp` (yazılabilir RAM dosya sistemi bağlanır). `run.sh` bu ağacı `target/rootfs`'te kurup `initrd.tar` yapar.
- ELF yükleyici: tcc'nin ürettiği çalıştırılabilirlerde segmentler sayfa hizalı değil (`0x403ddf` gibi) ve komşu segmentler sayfa paylaşabilir. Aynı sayfayı paylaşan segmentler artık aynı çerçeveyi kullanıp bayrakları birleştiriyor; `AT_PHDR`/`AT_PHENT`/`AT_PHNUM` yığına yazılıyor (musl'un TLS kurulumu program başlıklarını okur).
- Kernel heap 2 MiB'den 24 MiB'ye çıkarıldı (tcc ikilisi ve dosyalar çekirdek heap'ine okunuyor).
- `[ENOSYS] bilinmeyen sistem cagrisi N` günlüğü: eksik sistem çağrısı görünür kalsın diye.
- `tests/harness.py` (paylaşılan test altyapısı) ve `tests/tcc_test.py`.

## Nasıl doğrulandı

- Önce host'ta, aynı dosya yerleşimini simüle ederek tcc ile `hi.c` derlendi ve çalıştırıldı.
- Sonra OS içinde `tests/tcc_test.py` (13 adım geçti): `/usr/include` ve `/usr/lib` içeriği listelendi; `tcc -static -o /tmp/hi /usr/share/src/hi.c` ile musl başlıklarını kullanan bir C kaynağı (özyinelemeli `fib`, `printf`, `strlen`) derlendi; üretilen `/tmp/hi gunes` çalıştı ve `derleyici calisti: merhaba gunes (fib(20)=6765, uzunluk=5)` yazıp 7 koduyla çıktı. Kabukta `echo int main(){return 3;} > /tmp/t.c` ile yazılan kaynak derlendi ve 3 koduyla çıktı. Aynı kaynak ikinci kez derlendi ve çalıştı.
- `tests/shell_test.py` (23 adım) regresyon olmadan geçti; kernel açılış testleri (bellek, scheduler, kullanıcı alanı, dosya sistemi, musl C programları) geçti.
- Tek bir ENOSYS günlüğü çıkmadı: tcc'nin ihtiyaç duyduğu tüm sistem çağrıları M8'deki uyumluluk katmanında zaten vardı.
- Bu aşamada bir test hatası düzeltildi: `c-sys` borudan tek `read` ile `echo`'nun tüm çıktısını bekliyordu, oysa `echo` çıktıyı parça parça yazıyor; zamanlamaya bağlı aralıklı hata verdi. Test artık dosya sonuna kadar okuyor.

## Bilinen sınırlar

- `-run` (belleğe derle ve çalıştır) denenmedi; anonim `mmap` ile yürütülebilir bellek verildiği için çalışması muhtemel ama doğrulanmadı.
- Derleyici yalnızca bu OS'ta tcc; gcc/clang yok. Büyük, çok dosyalı projeler (make, autotools) denenmedi (kabuk betiği, `&&`, değişken, `make` yok).
- Dosya sistemi hâlâ bellekte: derlenen programlar yeniden başlatmada kaybolur (disk sürücüsü M6'dan ertelendi).
- Kaynaklar `echo` ile yazılabilir ama kabukta tırnak yok; karmaşık C kodu yazmak pratik değil (editör yok, `cat > dosya` ile Ctrl-D de çalışır ama denenmedi).
- tcc ve musl indirilen kaynaklardan derleniyor ve sağlama toplamları doğrulanmadı (betik `sha256sum` yazdırıyor, güvenilir bir referansla karşılaştırılmadı).
