#!/usr/bin/env python3
"""Ağ testi (virtio-net, ARP, IPv4, ICMP, UDP) QEMU'nun kullanıcı modu ağıyla: ağ geçidine ping, ana makineden
guest'e UDP (port yönlendirme) ve guest'ten ana makineye UDP. Kullanım: python3 -I tests/net_test.py"""
import socket
import sys
import threading
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Shell  # noqa: E402


def free_udp_port():
    probe = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    probe.bind(("127.0.0.1", 0))
    port = probe.getsockname()[1]
    probe.close()
    return port


FORWARD_PORT = free_udp_port()  # ana makine -> guest:7777
HOST_SERVER_PORT = free_udp_port()  # guest -> ana makine
shell = Shell(env={"QEMU_NETDEV_EXTRA": f",hostfwd=udp:127.0.0.1:{FORWARD_PORT}-:7777"})

shell.run(b"ifconfig", ["eth0", "mac 52:54:00", "ip 10.0.2.15", "ag gecidi 10.0.2.2"])
shell.run(b"ping 10.0.2.2 3", ["yanit verdi", "3 gonderildi, 3 yanit alindi"], absent=["zaman asimi"], timeout=60)
shell.run(b"ping 10.0.2.99 1", ["ulasilamiyor", "1 gonderildi, 0 yanit"], timeout=60)  # aynı ağda ama yok: ARP yanıtı gelmez
shell.run(b"ping 1.2.3", ["kullanim"])

# ---- ana makine -> guest: guest'te udpecho, ana makineden datagram ----
shell.run(b"udpecho 7777 &", [])
shell.wait_for(rb"udpecho: 7777 numarali portu dinliyorum", 20)
client = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
client.settimeout(10)
failures = 0
for text in (b"merhaba-ag", b"x" * 1000, b"son"):
    client.sendto(text, ("127.0.0.1", FORWARD_PORT))
    try:
        reply, _ = client.recvfrom(2048)
    except socket.timeout:
        reply = None
    ok = reply == text
    print(("[ok]   " if ok else "[HATA] ") + f"ana makine -> guest UDP yankisi ({len(text)} bayt)", flush=True)
    failures += 0 if ok else 1
client.sendto(b"cik", ("127.0.0.1", FORWARD_PORT))
client.recvfrom(2048)
time.sleep(0.5)
shell.run(b"", ["Bitti", "udpecho 7777 &"])

# ---- guest -> ana makine: ana makinede sunucu, guest'ten udpsend ----
server = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
server.bind(("127.0.0.1", HOST_SERVER_PORT))
server.settimeout(30)
received = {}


def serve():
    try:
        data, address = server.recvfrom(2048)
        received["data"] = data
        server.sendto(b"sunucu-yaniti", address)
    except socket.timeout:
        pass


thread = threading.Thread(target=serve)
thread.start()
shell.run(f"udpsend 10.0.2.2 {HOST_SERVER_PORT} selam konuk".encode(), ["sunucu-yaniti"], timeout=60)
thread.join()
ok = received.get("data") == b"selam konuk"
print(("[ok]   " if ok else "[HATA] ") + f"guest -> ana makine UDP: ana makine {received.get('data')!r} aldi", flush=True)
failures += 0 if ok else 1

shell.failures += failures
sys.exit(shell.finish())
