# Arka plan işleri (`&`, `jobs`, `fg`) ve /dev

## Ne yapıldı

- Kabuk: Satır sonundaki `&` boru hattını arka planda başlatır; kabuk beklemeden istemi döndürür ve `[numara] pid` yazar. `jobs` çalışanları listeler, `fg [numara]` bir işi ön plana alıp bitmesini bekler (numara yoksa en sonuncu). Biten işler her istemden önce toplanır ve `[numara] Bitti   komut` (kod sıfırdan farklıysa `Bitti (cikis kodu N)`) olarak bildirilir.
- Kernel: `wait4` artık `WNOHANG` bayrağını destekliyor (`try_wait`): bitmiş çocuk yoksa ama çalışan varsa 0 döner.
- `/dev` (`src/devfs.rs`): `null` (okuma hemen dosya sonu, yazma her şeyi yutar) ve `zero` (okumada sıfır baytlar). Arka plan işlerinin stdin'i, kullanıcı başka bir yönlendirme vermedikçe `/dev/null` olur: böylece arka plandaki bir program terminal girişini kabuğun elinden kapmaz.
- Kullanıcı kütüphanesi: `waitpid_nohang`.
- `tests/jobs_test.py`.

## Neden böyle

- `WNOHANG` ile yoklama: Kabuk istemde `read` içinde bloklandığından bir iş bittiği anda uyanıp bildiremez; bu yüzden bir sonraki istemden önce `WNOHANG` ile bitenleri toplar (bash'in bildirimi de benzer, ek olarak `SIGCHLD` kullanmıyoruz).
- stdin için `/dev/null`: Gerçek Unix'te arka plan işi terminalden okumaya kalkarsa `SIGTTIN` ile durdurulur. Bizde iş kontrolü sinyalleri (durdurma) yok; en basit güvenli çözüm girdiyi `/dev/null`'a bağlamak.
- Ön plan grubu: Arka plan işleri terminalin ön plan grubu olmadığı için Ctrl-C'den etkilenmez; `fg` onları ön plan grubu yapar, Ctrl-C artık onlara da gider (M11'deki mekanizma).

## Nasıl doğrulandı

- `tests/jobs_test.py` (20 adım): `/dev` içeriği, `/dev/null`'a yönlendirilen çıktının kaybolması (`cat /dev/null | wc` → `0 0 0`); `sleep 2 &` ile istemin hemen dönmesi, `jobs` listesi, iş sürerken başka komut çalışması, bitince `[N] Bitti   sleep 2 &` bildirimi ve `jobs`'ın boşalması; `cat &`'in terminal girişini kapmaması (sonraki komut kabuğa ulaşıyor ve cat'in bitişi bildiriliyor); `spin &` işinin `kill PID` ile sonlandırılması ve `Bitti (cikis kodu 143)`; Ctrl-C'nin arka plandaki `sleep 6 &`'i etkilememesi; `fg` ile ön plana alınan işin Ctrl-C ile durması (`[cikis kodu 130]`); iş yokken `fg` hatası; yanlış yerde `&` için sözdizimi hatası.
- `shell_test.py`, `signal_test.py`, `tcc_test.py`, `disk_test.py` regresyonsuz geçti.
- İlk çalıştırmada bir test beklentisi yanlış yerdeydi (hızlı biten `cat &`'in bildirimi bir sonraki komutun çıktısında geliyor); test düzeltildi, davranış doğruydu.

## Bilinen sınırlar

- Durdurma/devam ettirme (`Ctrl-Z`, `bg`, `SIGSTOP`/`SIGCONT`) yok; `fg` ile ön plana alınan işin stdin'i hâlâ `/dev/null` (iş sırasında terminalden girdi alamaz).
- İş numaraları sürekli artar (bash gibi yeniden kullanmaz); en çok 8 eş zamanlı iş.
- Bitiş bildirimi yalnızca bir sonraki komut satırında (istem hemen önce) yazılır, anında değil.
- `kill %1` gibi iş numarası sözdizimi yok, `kill PID` kullanılır.
- Boru hattında `&` yalnızca satırın sonunda geçerli; `a & b` (arka plan + sıralı komut) yok.
