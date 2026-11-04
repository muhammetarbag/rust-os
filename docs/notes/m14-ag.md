# Ağ: virtio-net, ARP, IPv4, ICMP, UDP

## Ne yapıldı

- `src/virtio_net.rs`: virtio-net, eski (legacy) PCI arayüzü. Alım (RX) kuyruğuna 32 tampon (her biri bir sayfa) önceden verilir; gönderim (TX) eş zamanlı (aygıt alana kadar yoklanır). Kesme kullanılmaz.
- `src/net.rs`: Ağ yığını.
  - Ethernet çerçeveleme, ARP (önbellek, sorgu, yanıt; gelen her ARP ve IP paketinden gönderen öğrenilir).
  - IPv4 (başlık sağlama toplamı doğrulanır ve üretilir, bölünmüş paketler atılır, bir sonraki sekme: aynı alt ağsa hedef, değilse ağ geçidi).
  - ICMP: gelen yankı isteklerine otomatik yanıt, giden yankı isteği için `ping`.
  - UDP ve UDP soketleri (bind, geçici port, gelen datagram kuyruğu, bloklayan `recvfrom`).
  - Sabit adres: 10.0.2.15/24, ağ geçidi 10.0.2.2 (QEMU kullanıcı modu ağı).
  - `netd` çekirdek iş parçacığı her zamanlayıcı vuruşunda gelen çerçeveleri işler.
- `src/sysnet.rs`: Linux numaralı `socket` (41), `sendto` (44), `recvfrom` (45), `bind` (49) (yalnızca IPv4 UDP); bu OS'a özgü `ping` (404) ve `netinfo` (405). `Handle` arayüzüne `bind`/`send_to`/`recv_from` eklendi.
- Kullanıcı kütüphanesi: soket sarmalayıcıları, `parse_ipv4`, `syscall6`. Programlar: `ifconfig`, `ping`, `udpecho`, `udpsend`.
- `run.sh`: QEMU'ya `-netdev user` + `virtio-net-pci` (eski mod). `QEMU_NETDEV_EXTRA` ile `hostfwd` gibi seçenekler eklenebilir.
- `tests/net_test.py`.

## Neden böyle

- Yoklama (polling): Aygıt kesmesi için PCI INTx yönlendirmesi ve PIC/IOAPIC yapılandırması gerekir. Bir iş parçacığının 10 ms'de bir kuyruğu boşaltması, gecikme maliyetine karşılık sürücüyü çok sadeleştirdi. Bekleyen çağrılar (`ping`, ARP, `recvfrom`) kendileri de `process_incoming` çağırıp bir vuruş uyuyor, yani gecikmenin tabanı yaklaşık 10 ms.
- Eski virtio arayüzü ve paket başlığı: Aynı disk sürücüsünde olduğu gibi G/Ç portlarıyla programlanır; özellik pazarlığında yalnızca MAC okunur (sağlama toplamı ya da bölümleme boşaltma yok), böylece paket başlığı sabit 10 bayt.
- Sabit IP: DHCP yok; QEMU'nun varsayılanı sabit olduğu için çalışıyor, gerçek bir ağda yapılandırma gerekir.
- Gönderenin MAC'ini öğrenmek: Yanıt verirken (ör. ICMP yankı yanıtı) ARP bekleyip engellenmemek için, gelen IP çerçevesinin kaynak MAC'i "bir sonraki sekme" olarak önbelleğe alınır; ağ iş parçacığı kendi yanıtlarında hiç bloklanmaz.
- `ping` için özel sistem çağrısı: Linux'ta ICMP için ham ya da "ping" soketleri gerekir; tam uyum yerine bilinçli bir basitleştirme.

## Nasıl doğrulandı (`tests/net_test.py`, 12 adım, gerçek karşı taraflarla)

- `ifconfig`: MAC (`52:54:00...`), IP, ağ geçidi doğru.
- `ping 10.0.2.2 3`: üçü de yanıtlandı (QEMU ağ geçidi). `ping 10.0.2.99`: ARP yanıtı gelmediği için `ulasilamiyor`; hatalı IP biçimi kullanım mesajı verdi.
- Ana makine → guest: QEMU port yönlendirmesiyle (`hostfwd=udp`), ana makinedeki bir Python soketi guest'teki `udpecho`'ya 10, 1000 ve 3 baytlık datagramlar gönderdi; üçü de birebir yankılandı; `cik` ile süreç sonlandı ve iş bildirimi geldi.
- Guest → ana makine: Ana makinede UDP sunucusu açıldı, guest'ten `udpsend 10.0.2.2 PORT selam konuk` gönderildi; sunucu `selam konuk`'u aldı ve cevabı (`sunucu-yaniti`) guest'te yazıldı. Bu, ARP + IPv4 + UDP'nin her iki yönde çalıştığını gösterir.
- `shell_test`, `tcc_test`, `signal_test`, `jobs_test`, `disk_test` ve kernel açılış testleri regresyonsuz geçti (ağ iş parçacığı zamanlayıcı testlerinin tabanına dahil).
- İlk çalıştırmada bir test beklentisi yanlıştı: Olmayan bir yerel adrese `ping` zaman aşımı değil "ulaşılamıyor" (`-113`) döndürüyor, çünkü ARP çözülemiyor; doğru davranış buydu, program çıktısı ve test düzeltildi.

## Bilinen sınırlar

- TCP, DHCP, DNS çözümleyici, ham soketler, çoklu yayın, IPv6, IP bölünmesi/birleştirmesi yok.
- UDP sağlama toplamı gönderilirken 0 (IPv4'te geçerli), alınırken doğrulanmaz.
- Gelen çerçeveler en çok 10 ms'de bir toplanır ve yalnızca 32 alım tamponu var; yoğun bir patlamada paket kaybı olabilir.
- Ping süresi 10 ms'lik zamanlayıcı vuruşuyla ölçülür (üst sınır olarak yazılır, yani 10 ms'den küçüğü ayırt edilmez).
- Tek ağ kartı, sabit adres; alınan datagram kuyruğu soket başına 64 ile sınırlı.
- Disk (`blockdev.rs`) ile ağ sürücüsünün sanal kuyruk kodu kopya (ortak bir `virtqueue` modülü yapılabilir).
