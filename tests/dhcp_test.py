#!/usr/bin/env python3
"""DHCP ve DNS testi. QEMU'nun kullanıcı modu ağı varsayılandan FARKLI bir alt ağla (192.168.76.0/24, istemci .20) başlatılır:
adres sabit değerden (10.0.2.15) gelemez, yalnızca DHCP'den gelebilir. DNS iki yoldan sınanır: QEMU'nun yerleşik DNS'i
(ana makinenin çözümleyicisine iletir; `localhost`) ve ana makinede çalışan sahte bir DNS sunucusu (`/tmp/resolv.conf` ile
gösterilir; A kaydı, NXDOMAIN, yanıt vermeyen sunucu), ardından `wget` ve `nc` ile adla bağlanma.
Kullanım: python3 -I tests/dhcp_test.py"""
import http.server
import os
import socket
import struct
import sys
import tempfile
import threading

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Shell  # noqa: E402

GUEST_IP = "192.168.76.20"
HOST_IP = "192.168.76.2"  # ana makine, guest'in gözünden (QEMU ağ geçidi = ana makine)
failures = 0


def check(name, ok, detail=""):
    print(("[ok]   " if ok else "[HATA] ") + name + (f"  {detail}" if detail and not ok else ""), flush=True)
    return 0 if ok else 1


def free_port(kind=socket.SOCK_STREAM):
    probe = socket.socket(socket.AF_INET, kind)
    probe.bind(("127.0.0.1", 0))
    port = probe.getsockname()[1]
    probe.close()
    return port


# ---- sahte DNS sunucusu: ornek.lab -> 192.168.76.2, diğer adlar NXDOMAIN ----
dns_socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
dns_socket.bind(("127.0.0.1", 0))
DNS_PORT = dns_socket.getsockname()[1]
dns_queries = []


def dns_server():
    while True:
        try:
            data, address = dns_socket.recvfrom(512)
        except OSError:
            return
        if len(data) < 17:
            continue
        end = 12
        labels = []
        while data[end]:
            labels.append(data[end + 1 : end + 1 + data[end]].decode())
            end += 1 + data[end]
        question = data[12 : end + 5]
        name = ".".join(labels)
        dns_queries.append(name)

        def encode(target):
            return b"".join(bytes([len(label)]) + label.encode() for label in target.split(".")) + b"\0"

        def cname(target, ttl=60):
            rdata = encode(target)
            return b"\xc0\x0c" + struct.pack(">HHIH", 5, 1, ttl, len(rdata)) + rdata

        def a_record(ttl):
            return b"\xc0\x0c" + struct.pack(">HHIH", 1, 1, ttl, 4) + socket.inet_aton(HOST_IP)

        # ad -> yanıttaki kayıtlar (CNAME'ler yalnızca takma ad verir; çözümleyici hedefi yeniden sorgulamalı)
        records = {
            "ornek.lab": [a_record(60)],
            "kisa.lab": [a_record(2)],
            "alias.lab": [cname("ornek.lab")],
            "zincir.lab": [cname("alias.lab")],
            "birlesik.lab": [cname("ornek.lab"), a_record(60)],
            "dongu.lab": [cname("dongu.lab")],
        }
        if name in records:
            answers = records[name]
            header = data[:2] + struct.pack(">HHHHH", 0x8180, 1, len(answers), 0, 0)
            dns_socket.sendto(header + question + b"".join(answers), address)
        else:
            header = data[:2] + struct.pack(">HHHHH", 0x8183, 1, 0, 0, 0)  # NXDOMAIN
            dns_socket.sendto(header + question, address)


threading.Thread(target=dns_server, daemon=True).start()

# ---- ana makine tarafı HTTP ve yankı sunucusu ----
payload = os.urandom(50_000)
webroot = tempfile.mkdtemp(prefix="dhcp-test-")
with open(os.path.join(webroot, "rnd.bin"), "wb") as handle:
    handle.write(payload)


class Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=webroot, **kwargs)

    def log_message(self, *args):
        pass


http_server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
HTTP_PORT = http_server.server_address[1]
threading.Thread(target=http_server.serve_forever, daemon=True).start()

echo_server = socket.socket()
echo_server.bind(("127.0.0.1", 0))
echo_server.listen(2)
ECHO_PORT = echo_server.getsockname()[1]
echo_log = {}


def echo_once():
    connection, _ = echo_server.accept()
    received = b""
    while True:
        chunk = connection.recv(4096)
        if not chunk:
            break
        received += chunk
        connection.sendall(chunk)
    echo_log["data"] = received
    connection.close()


shell = Shell(env={"QEMU_NETDEV_EXTRA": f",net=192.168.76.0/24,dhcpstart={GUEST_IP}"})

# ---- DHCP ----
boot_log = shell.clean().decode(errors="replace")
failures += check(
    "acilista dhcp adresi aldi (192.168.76.20, ag gecidi .2, dns .3)",
    f"dhcp: ip {GUEST_IP}, maske 255.255.255.0, ag gecidi {HOST_IP}, dns 192.168.76.3" in boot_log,
    next((line for line in boot_log.splitlines() if "dhcp" in line), "dhcp satiri yok"),
)
shell.run(
    b"ifconfig",
    [f"ip {GUEST_IP}", "maske 255.255.255.0", f"ag gecidi {HOST_IP}", "dns 192.168.76.3", "yapilandirma dhcp"],
    absent=["10.0.2.15", "yapilandirma sabit"],
)
shell.run(f"ping {HOST_IP} 2".encode(), ["2 gonderildi, 2 yanit alindi"], timeout=60)  # yeni alt ağda ARP + ICMP çalışıyor

# ---- DNS: QEMU'nun yerleşik DNS'i (ana makinenin çözümleyicisine iletir) ----
shell.run(b"nslookup localhost", ["Sunucu: 192.168.76.3#53", "Adres: 127.0.0.1"], timeout=60)

# ---- DNS: ana makinedeki sahte sunucu ----
shell.run(f"nslookup ornek.lab {HOST_IP}:{DNS_PORT}".encode(), [f"Sunucu: {HOST_IP}#{DNS_PORT}", "Ad: ornek.lab", f"Adres: {HOST_IP}"], timeout=30)
shell.run(f"nslookup yok.lab {HOST_IP}:{DNS_PORT}".encode(), ["yok.lab bulunamadi"], absent=["Adres:"], timeout=30)
shell.run(f"echo nameserver {HOST_IP}:{DNS_PORT} > /tmp/resolv.conf".encode(), [])
shell.run(b"nslookup ornek.lab", [f"Sunucu: {HOST_IP}#{DNS_PORT}", f"Adres: {HOST_IP}"], timeout=30)  # resolv.conf kullanıldı
failures += check("sahte DNS sunucusu sorguları gördü", dns_queries.count("ornek.lab") >= 2 and "yok.lab" in dns_queries, repr(dns_queries))

# ---- CNAME zincirleri (yanıtta yalnızca takma ad: çözümleyici hedefi yeniden sorgular) ----
server_arg = f"{HOST_IP}:{DNS_PORT}"
for alias, expect_queries in [("alias.lab", ["alias.lab", "ornek.lab"]), ("zincir.lab", ["zincir.lab", "alias.lab", "ornek.lab"]), ("birlesik.lab", ["birlesik.lab"])]:
    start = len(dns_queries)
    shell.run(f"nslookup {alias} {server_arg}".encode(), [f"Adres: {HOST_IP}"], timeout=30)
    failures += check(f"{alias}: CNAME zinciri izlendi (sorgular {expect_queries})", dns_queries[start:] == expect_queries, repr(dns_queries[start:]))
shell.run(f"nslookup dongu.lab {server_arg}".encode(), [], absent=["Adres:"], timeout=60)  # CNAME döngüsü sonsuz sürmez
failures += check("CNAME dongusu en cok 9 sorguda kesildi", dns_queries.count("dongu.lab") <= 9, str(dns_queries.count("dongu.lab")))

# ---- önbellek (resolve: ping/wget/nc; nslookup önbelleği kullanmaz) ----
shell.run(b"ping kisa.lab 1", ["1 gonderildi, 1 yanit alindi"], timeout=60)
first = dns_queries.count("kisa.lab")
shell.run(b"ping kisa.lab 1", ["1 gonderildi, 1 yanit alindi"], timeout=60)
failures += check("ilk ping adi DNS'ten cozdu, ikincisi onbellekten (yeni sorgu yok)", first == 1 and dns_queries.count("kisa.lab") == 1, f"{first} -> {dns_queries.count('kisa.lab')}")
import time as _time
_time.sleep(3.2)  # kayıt ömrü 2 sn
shell.run(b"ping kisa.lab 1", ["1 gonderildi, 1 yanit alindi"], timeout=60)
failures += check("omur dolunca ad yeniden sorgulandi", dns_queries.count("kisa.lab") == 2, str(dns_queries.count("kisa.lab")))
start = len(dns_queries)
shell.run(f"wget http://alias.lab:{HTTP_PORT}/rnd.bin /tmp/a1.bin".encode(), ["50000 bayt indirildi"], absent=["cozumlenemedi"], timeout=120)
after_first = len(dns_queries)
shell.run(f"wget http://alias.lab:{HTTP_PORT}/rnd.bin /tmp/a2.bin".encode(), ["50000 bayt indirildi"], timeout=120)
failures += check("wget CNAME'li adi cozdu (alias.lab, ornek.lab); ikinci wget onbellekten", dns_queries[start:after_first] == ["alias.lab", "ornek.lab"] and len(dns_queries) == after_first, repr(dns_queries[start:]))

# ---- adla bağlanma ----
shell.run(f"wget http://ornek.lab:{HTTP_PORT}/rnd.bin /tmp/rnd.bin".encode(), ["50000 bayt indirildi"], absent=["cozumlenemedi"], timeout=120)
shell.run(b"sum /tmp/rnd.bin", [f"bayt=50000 toplam={sum(payload)}"])
echo_thread = threading.Thread(target=echo_once)
echo_thread.start()
segment = shell.run(f"echo adla-baglanti | nc ornek.lab {ECHO_PORT}".encode(), [], timeout=60)
echo_thread.join(timeout=30)
failures += check("nc adla baglandi ve yanki geldi", segment.count("adla-baglanti") == 2 and echo_log.get("data") == b"adla-baglanti\n", repr(segment))
shell.run(f"wget http://yok.lab:{HTTP_PORT}/rnd.bin".encode(), ["yok.lab cozumlenemedi (-2)"], timeout=30)

# ---- yanıt vermeyen DNS sunucusu: zaman aşımı ----
silent = free_port(socket.SOCK_DGRAM)  # kimse dinlemiyor
shell.run(f"echo nameserver {HOST_IP}:{silent} > /tmp/resolv.conf".encode(), [])
shell.run(b"nslookup ornek.lab", ["sunucu yanit vermedi"], timeout=60)

shell.failures += failures
sys.exit(shell.finish())
