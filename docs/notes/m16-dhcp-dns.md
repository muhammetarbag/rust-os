# DHCP ve DNS

## Ne yapıldı

- `src/dhcp.rs` (yeni): DHCP istemcisi, bir çekirdek iş parçacığı (`dhcpd`). DISCOVER (yayın) → OFFER → REQUEST → ACK; maske, ağ geçidi, DNS ve kira süresi seçenekleri okunur. 4 deneme (1, 2, 3, 4 sn bekleme). Yanıt gelmezse `net::DEFAULT_CONFIG` (QEMU'nun varsayılanı, 10.0.2.15) kalır ve bu konsola yazılır. `main.rs` kabuğu açmadan önce `dhcp::wait_until_done()` ile bitmesini bekler.
- `net.rs`: Sabit `LOCAL_IP`/`GATEWAY`/`NETMASK` kalktı; `Config { ip, netmask, gateway, dns, dhcp, lease }` ve `config()`/`local_ip()`. DHCP başlarken adres 0.0.0.0 olur (paketlerin kaynağı böyle çıkar), yapılandırma değişince ARP önbelleği temizlenir. UDP 68 numaralı porta gelen paketler `dhcp::handle_reply`'a gider. Çekirdek içi istemciler için `send_udp`.
- UDP soketinde `SO_RCVTIMEO`: `setsockopt` (54) `struct timeval`'i vuruşa çevirir; süre dolunca `recvfrom` `EAGAIN` (-11) döner. Zaman aşımlı alma her vuruşta kuyruğa bakar (süresizde `WaitQueue` kullanılır).
- `netinfo` (405) 28 bayt: MAC, IP, ağ geçidi, DHCP bayrağı, DNS, maske, kira.
- Kullanıcı kütüphanesi: `resolve(ad)` / `resolve_with(ad, sunucu)` (UDP, A kaydı, sıkıştırılmış adlar, 3 deneme x 2 sn), `dns_server()`, `parse_server`, `set_recv_timeout`, `NetInfo`.
- DNS sunucusu seçimi: `/tmp/resolv.conf` içinde `nameserver A.B.C.D[:PORT]` varsa o (çalışma anında değiştirilebilir, testler böyle kullanır), yoksa DHCP'nin verdiği.
- Programlar: `nslookup AD [SUNUCU[:PORT]]`; `wget`, `nc`, `ping` artık IPv4 yerine ad da kabul eder; `ifconfig` maske, DNS ve yapılandırma kaynağını (dhcp/sabit) gösterir.
- `tests/dhcp_test.py`. Ayrıca `fstest`in iç dizi kapasitesi 32 → 64 (`/bin` 33 girişe çıktı, test kernel açılışını panikletiyordu).

## Neden böyle

- DNS çözümleyici kullanıcı alanında (libc gibi): çekirdeğe ad çözümleme koymak yerine yalnızca soket + zaman aşımı sağlandı. `SO_RCVTIMEO` bu yüzden eklendi.
- `Config` tek kilitli yapı: DHCP yanıtı gelirken `netd` ile okuyucular çakışmasın.
- DHCP istemcisi yayın bayrağı (0x8000) ister: adresimiz yokken sunucunun unicast cevabını almak zor, yayın cevabı mevcut IP süzgecinden (hedef = yayın) geçer.
- Aynı adresi sabit yedekle de vermesi (QEMU her ikisinde de 10.0.2.15 verir) testi zorlaştırıyordu, çünkü adres DHCP'den mi sabitten mi geldiği ayırt edilemezdi. Test bu yüzden QEMU'yu 192.168.76.0/24 alt ağıyla başlatır: bu adres yalnızca DHCP'den gelebilir.
- `resolv.conf` yolu `/tmp`: kök dosya sistemi salt okunur, `/tmp` RAM'de ve yazılabilir; DNS sunucusunu testte ana makineye yönlendirmenin en basit yolu.

## Nasıl doğrulandı (`tests/dhcp_test.py`, gerçek karşı taraflarla)

- QEMU `net=192.168.76.0/24,dhcpstart=192.168.76.20` ile: açılışta `dhcp: ip 192.168.76.20, maske 255.255.255.0, ag gecidi 192.168.76.2, dns 192.168.76.3, kira 86400 sn`; `ifconfig` aynısını ve "yapilandirma dhcp"yi gösterir, `10.0.2.15` görünmez; yeni alt ağda `ping 192.168.76.2` (ARP + ICMP) çalışır.
- DNS, QEMU'nun yerleşik sunucusu: `nslookup localhost` → `127.0.0.1` (sorgu DHCP'nin verdiği 192.168.76.3'e gitti, QEMU ana makinenin çözümleyicisine iletti).
- DNS, ana makinedeki sahte sunucu (UDP, gerçek paketler): `ornek.lab` → A kaydı, `yok.lab` → NXDOMAIN (`bulunamadi`), `/tmp/resolv.conf` ile sunucu değişti, sunucu sorguları gördü; yanıt vermeyen sunucu → `sunucu yanit vermedi` (3 deneme sonrası).
- Adla bağlanma: `wget http://ornek.lab:PORT/rnd.bin` ile 50 000 bayt indirildi ve toplam doğru; `nc ornek.lab PORT` yankı sunucusunda gidiş-dönüş; çözülemeyen adda `wget` `yok.lab cozumlenemedi (-2)`.
- Negatif kontrol: DNS ayrıştırıcısı bilerek bozulunca (A kaydının son baytı değişti) 6 adım düştü (`nslookup` x3, `wget`, `sum`, `nc`); kod geri yüklendi.
- Regresyon: `shell_test`, `tcc_test`, `disk_test`, `signal_test`, `jobs_test`, `tcp_test` ve kernel açılış testleri geçti. `net_test` ilk koşuda `ping 1.2.3` yüzünden düştü (aşağıda "Bilinen sınırlar"da açıklanan çözümleyici hatası); düzeltmeden sonra `net_test` yeniden koşturuldu ve geçti.

## Bilinen sınırlar

- Kira yenileme (T1/T2), `DHCPRELEASE`, `DHCPNAK` sonrası yeniden başlama ve birden fazla sunucu/seçenek (domain, NTP) yok; kira süresi yalnızca gösterilir. Adres kira dolunca değişmez.
- DHCP açılışta bir kez ve tek arabirim için çalışır; adres elle değiştirilemez.
- DNS: yalnızca UDP, yalnızca A kaydı ve ilk A yanıtı; CNAME zincirini takip etmez (sunucunun yanıta eklediği A kaydını kullanır); TCP'ye geçiş (kesilmiş yanıt), önbellek, arama alanı (`search`), `/etc/hosts` ve IPv6 (AAAA) yok. Yanıtlar 512 bayt ile sınırlı.
- `localhost` DNS'ten 127.0.0.1 döner ama yerel (loopback) arabirim yok; guest kendisine bağlanamaz.
- Çözümleyici her sorguda yeni bir UDP soketi açar ve kimlik (id) süreç numarasından türetilir (güvenlik amaçlı rastgele değil).
- `SO_RCVTIMEO` yalnızca UDP soketlerinde; TCP `read`'inde zaman aşımı yok.
- Yalnızca rakam ve noktadan oluşan geçersiz IPv4'ler (`1.2.3`) ad sayılmaz, DNS'e sorulmadan `-22` döner. İlk sürümde sorulduğu için QEMU'nun DNS'i (ana makinenin `getaddrinfo`'su) `1.2.3`'ü `1.2.0.3` diye çözdü ve `net_test`teki `ping 1.2.3` kullanım mesajı yerine zaman aşımı verdi; çözümleyici düzeltildi, test değişmedi.
