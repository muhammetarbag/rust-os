# Yol haritası 2 (M0-M9 bittikten sonra)

Çalışma biçimi: Sırayla ilerlenir. Her madde bitince testleri çalıştırılır, not yazılır (`docs/notes/`), commit atılır,
sonraki maddeye geçilir. Her maddenin "bitti ölçütü", otomatik bir testle (gerçek karşı tarafla ya da kernel açılış
testiyle) gösterilebilir olmak zorunda. Tahminler kabadır; sıra ve kapsam gerçeğe göre güncellenir.

Zaten yapılanlar (M0-M9'a ek): kalıcı disk (ext2), ekran konsolu, sinyaller ve Ctrl-C, arka plan işleri,
copy-on-write `fork`, ağ (ARP/IPv4/ICMP/UDP).

## A. TCP ve ilk ağ uygulamaları
- TCP durum makinesi (3'lü el sıkışma, veri, ACK, yeniden gönderim, FIN ile kapanış, RST), pencere/MSS.
- Linux numaralı `SOCK_STREAM` soketleri: `connect`, `listen`, `accept`, `read`/`write`/`close`, `shutdown`.
- Programlar: `nc` (istemci), `wget` (HTTP/1.0 GET), `httpd` (dosya sunan basit HTTP sunucusu).
- Bitti ölçütü: Guest'ten ana makinedeki bir HTTP sunucusuna 100 KB'lık dosya indirilir (bayt bayt doğru); ana makineden
  guest'teki `httpd`'ye (port yönlendirmeyle) istek atılıp tcc ikilisi (400+ KB) indirilir ve orijinalle karşılaştırılır;
  kapalı porta bağlanma `ECONNREFUSED` verir.

## B. DHCP ve DNS
- DHCP istemcisi (adres, ağ geçidi, DNS sunucusu açılışta öğrenilir; sabit adres yedek olarak kalır).
- DNS çözümleyici (UDP, A kaydı) ve `nslookup`; `wget`/`nc` ad kabul eder.
- Bitti ölçütü: Adres DHCP'den gelir (QEMU kullanıcı modu ağı yanıtlar); `nslookup` ana makinenin çözebildiği bir adı
  (ör. `localhost`) çözer; `wget` bir adla indirir.

## C. Kullanıcı sinyal işleyicileri ve iş kontrolü
- `rt_sigaction`, `rt_sigprocmask`, `rt_sigreturn`: kullanıcı yığınına sinyal çerçevesi kurma, işleyiciyi çağırma, geri dönme.
- `SIGSEGV` yakalama, `SIGCHLD`, `SIGALRM` (`alarm`), `SIGPIPE`; `SIGSTOP`/`SIGCONT`, Ctrl-Z, kabukta `bg`.
- Bitti ölçütü: C programı `signal(SIGINT, işleyici)` ile Ctrl-C'yi yakalar ve devam eder; `alarm` ile zamanlayıcı sinyali
  gelir; `SIGSEGV` işleyicisi çağrılır; kabukta Ctrl-Z ile durdurulan iş `bg`/`fg` ile devam eder.

## D. Kullanıcı alanı araçları
- Çekirdek: `rename`, `ftruncate`, `utimensat` (zaman damgaları), `fsync`.
- Araçlar: `cp`, `mv`, `head`, `tail`, `ls -l`, `touch`, `sort`, `uniq`, `tee`, `more`, küçük bir metin düzenleyici (`ed` tarzı ya da satır düzenleyici).
- Bitti ölçütü: OS içinde bir C dosyası düzenleyici ile yazılır, `tcc` ile derlenir, çalıştırılır; araçlar kendi testlerini geçer.

## E. Depolama cilası
- Sanal kuyruk kodunu (disk + ağ) ortak modüle çıkarma.
- ext2 için blok önbelleği (okuma) ve `rename`/`ftruncate`/zaman damgaları desteği.
- Bitti ölçütü: Aynı iş yükü önbellekle belirgin biçimde az disk isteği yapar (sayaçla gösterilir); disk testi ve `e2fsck` temiz.

## F. Sağlamlaştırma (sırası boşluklara göre)
- Kernel yığınlarına koruma sayfası, taşma tespiti; kullanıcı yığını büyümesi (isteğe bağlı sayfa).
- Kesme tabanlı aygıt G/Ç (en az ağ için) ve ağ gecikmesini düşürme.
- Fırsat olursa: SMP (ikinci çekirdeği uyandırma) başlangıcı.
- Bitti ölçütü: Her biri ayrı bir testle gösterilir; SMP yalnızca ikinci çekirdeğin çalıştığını göstermekle sınırlı.
