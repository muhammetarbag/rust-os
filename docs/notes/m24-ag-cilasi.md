# Ağ cilası: loopback, Reno, sıfır pencere düzeltmesi (H4, 1. kısım)

## Ne yapıldı

- Loopback (`src/net.rs`): `127.0.0.0/8` ve kendi ağ adresimiz (`is_local`) ağa çıkmaz. `send_ip` paketi (IP başlığı, sağlama toplamı dahil) `LOOPBACK` kuyruğuna koyar ve
  `netd`'yi uyandırır; `process_incoming` kuyruğu boşalana kadar `handle_ipv4` ile işler (çerçeve yok: ARP öğrenmesi atlanır). Kaynak adresi hedefle aynıdır (`source_for`, Linux gibi): 127.0.0.1'e
  bağlanan 127.0.0.1'den, 10.0.2.15'e bağlanan 10.0.2.15'ten konuşur. TCP sağlama toplamı artık IP başlığındaki hedefle doğrulanır (`handle_segment(kaynak, hedef, paket)`).
  ICMP (`ping 127.0.0.1`) ve UDP de loopback'ten geçer.
- TCP Reno tıkanıklık denetimi (`src/tcp.rs`): `cwnd` (başlangıç 10 segment, RFC 6928), `ssthresh`, yavaş başlangıç (her ACK'te +1 segment), tıkanıklık sakınma (RTT başına ≈ +1 segment),
  3 yinelenen ACK'te hızlı yeniden gönderim (`ssthresh` = uçuştaki verinin yarısı, `cwnd = ssthresh`) ve zaman aşımında `cwnd = 1 segment`. Gönderilebilen miktar `min(snd_wnd, cwnd) - uçuştaki`.
  Hızlı kurtarma `recover` (= `snd_max` anı) onaylanana dek sürer; bu sürede yinelenen ACK'ler yeni bir yeniden gönderim tetiklemez (kayıp olayı başına bir kez).
- Sayaçlar: yeni sistem çağrısı `tcpstats` (411) ve `tcpstats` aracı: yeniden gönderim, hızlı yeniden gönderim, zaman aşımı, ulaşılan en büyük `cwnd`, son `ssthresh`.

## Bulunan ve düzeltilen hatalar (loopback'in ortaya çıkardığı)

1. Yerel kuyruk ilk denemede çığa dönüştü ve çekirdek bellek tükenmesiyle (`memory allocation failed`) panikledi. Neden: segmentler `tcb` kilidi altında üretilip kilit dışında gönderiliyordu; iki bağlam
   (yazan süreç ve `netd`) kilit bırakıldıktan sonra birbirini geçince segmentler kuyruğa sırasız girdi, alıcı dup ACK'ler üretti, gönderici bütün pencereyi yeniden yolladı, yeni dup ACK'ler yeni
   yeniden gönderimler tetikledi. Düzeltme: yerel bağlantılarda `build_output` segmentleri kilit ALTINDA doğrudan kuyruğa koyar (kuyruğa koymak uyumaz); ayrıca kayıp olayı başına tek hızlı yeniden gönderim.
2. Gerçek bir TCP hatası (yalnız loopback'te görünür oldu): sıfır pencerede 1 baytlık yoklama hemen gönderiliyor ve `snd_nxt` ilerletiliyordu. Alıcı baytı (pencere sıfır) atar; pencere açılınca gönderici
   yoklama baytının ARDINDAN devam eder, alıcı atılan baytı bekler, sonraki her segment sırasız sayılır, yinelenen ACK'ler 3'e ulaşır ve sahte hızlı yeniden gönderim olur. Düzeltme: yoklama yalnızca
   zamanlayıcı dolunca (`probe_due`) ve `snd_nxt`'yi ilerletmeden gider; pencere açılınca veri yoklama baytı dahil `snd_una`'dan sürer. İz, halka tamponda tutulan son 80 segmentle yakalandı
   (seri porta yazdırmak zamanlamayı bozup hatayı gizliyordu).
- Etkisi: 434 KB loopback indirmesi 0,3 sn (düzeltmeden önce ≈ 6 sn ve bellek tükenmesi); `tcp_test` ≈ 360 sn → ≈ 160 sn (kayıplı hatlardaki gereksiz yoklama/yeniden gönderimler gitti).

## Nasıl doğrulandı (`tests/loopback_test.py`, ana makine gerekmez)

- `ping 127.0.0.1`; UDP: `udpecho` + `udpsend 127.0.0.1`; TCP: `httpd` + `wget http://127.0.0.1` ile 434 528 baytlık `tcc` ikilisi birebir aynı (`sum`), 0,3 sn (< 10 sn denetimi),
  `http://10.0.2.15` (kendi adresimiz) ile de, 404, `nc` (tek süreç) ile yerel HTTP isteği, kapalı porta `ECONNREFUSED`.
- Kayıpsız aktarımda `tcpstats` farkı: yeniden gönderim ve zaman aşımı 0; `cwnd` başlangıç değerinin (14 600) üstüne çıktı (yavaş başlangıç).
- `netdrop 20` (≈ %5 kayıp) ile aynı indirme birebir aynı; yeniden gönderim sayacı arttı, `ssthresh` düştü.
- Testi 5 kez art arda koşturmak sahte hızlı yeniden gönderimi yoklama düzeltmesinden önce üretiyordu (zamanlamaya bağlı); düzeltmeden sonra 5/5 temiz.
- Negatif kontrol: `cwnd` büyümesini kapatma ve `ssthresh`'ı düşürmeme ayrı ayrı yakalandı.
- Regresyon: 20/20 (`tcp_test` dahil: pencere yönetimi, kayıplı hat).

## Bilinen sınırlar

- Reno basit: SACK, gecikmeli ACK, RTT ölçümü (RTO sabit 1 sn başlangıç, ikiye katlanan) ve `cwnd` doğrulaması yok; hızlı kurtarmada Reno'nun "şişirme" (+3 MSS) adımı yok, yeniden gönderim go-back-N.
- Loopback paketleri `lose()` (netdrop) kayıp enjeksiyonuna da tabidir; MTU/bölme yok (MSS 1460 loopback'te de).
- `tcpstats` sayaçları sistem geneli (bağlantı başına değil).
