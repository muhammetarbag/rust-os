#!/usr/bin/env python3
"""TCP testi, gerçek karşı taraflarla (QEMU kullanıcı modu ağı):
  guest -> ana makine: wget ile 100 KB indirme (dosyaya ve boruya), 404, nc ile yankı sunucusu, nc ile 100 KB yükleme,
                       kapalı porta bağlanma (ECONNREFUSED)
  pencere yönetimi:    yavaş okuyan guest (alıcı penceresi dolar), yavaş okuyan ana makine (guest'in gönderim penceresi)
  paket kaybı:         `netdrop N` ile segmentlerin ortalama 1/N'i (sözde rastgele) düşürülürken indirme ve yükleme; yeniden gönderim sayaçları
  ana makine -> guest: guest'teki httpd'den (port yönlendirmeyle) tcc ikilisini (400+ KB) indirme, 404, çoklu istek,
                       kayıplı ağda da aynısı
Kullanım: python3 -I tests/tcp_test.py"""
import hashlib
import http.server
import os
import re
import socket
import sys
import tempfile
import threading
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import ROOT, Shell  # noqa: E402


def free_port():
    probe = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    probe.bind(("127.0.0.1", 0))
    port = probe.getsockname()[1]
    probe.close()
    return port


def check(name, ok, detail=""):
    print(("[ok]   " if ok else "[HATA] ") + name + (f"  {detail}" if detail and not ok else ""), flush=True)
    return 0 if ok else 1


failures = 0

# ---- ana makine tarafı sunucular ----
payload = os.urandom(100_000)
payload_sum = sum(payload)
webroot = tempfile.mkdtemp(prefix="tcp-test-")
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

# Yankı sunucusu: gelen her şeyi geri yollar, istemci yazmayı kapatınca (FIN) kapatır
echo_server = socket.socket()
echo_server.bind(("127.0.0.1", 0))
echo_server.listen(4)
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


# Yutucu sunucu: gelen her şeyi sayar ve toplar (guest -> ana makine yükleme)
sink_server = socket.socket()
sink_server.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)  # küçük alım tamponu: pencere çabuk kapanır
sink_server.bind(("127.0.0.1", 0))
sink_server.listen(4)
SINK_PORT = sink_server.getsockname()[1]
sink_log = {}


def sink_once(delay=0):
    connection, _ = sink_server.accept()
    time.sleep(delay)  # yavaş okuyan alıcı: veri çekirdek tamponlarında birikir, pencere kapanır
    received = b""
    while True:
        chunk = connection.recv(65536)
        if not chunk:
            break
        received += chunk
    sink_log["data"] = received
    connection.close()


CLOSED_PORT = free_port()  # kimse dinlemiyor
FORWARD_PORT = free_port()  # ana makine -> guest:8080

shell = Shell(env={"QEMU_NETDEV_EXTRA": f",hostfwd=tcp:127.0.0.1:{FORWARD_PORT}-:8080"})

# ---- guest -> ana makine ----
shell.run(
    f"wget http://10.0.2.2:{HTTP_PORT}/rnd.bin /tmp/rnd.bin".encode(),
    ["100000 bayt indirildi"],
    absent=["eksik", "hatasi"],
    timeout=120,
)
shell.run(b"sum /tmp/rnd.bin", [f"bayt=100000 toplam={payload_sum}"])
shell.run(f"wget http://10.0.2.2:{HTTP_PORT}/rnd.bin | sum".encode(), [f"bayt=100000 toplam={payload_sum}"], timeout=120)
shell.run(f"wget http://10.0.2.2:{HTTP_PORT}/yok.bin".encode(), ["sunucu yaniti", "404"])
shell.run(f"nc 10.0.2.2 {CLOSED_PORT}".encode(), ["baglanti kurulamadi (-111)"], timeout=60)  # RST -> ECONNREFUSED

echo_thread = threading.Thread(target=echo_once)
echo_thread.start()
segment = shell.run(f"echo merhaba-tcp | nc 10.0.2.2 {ECHO_PORT}".encode(), [], timeout=60)
echo_thread.join(timeout=30)
failures += check("nc yankisi: cikti guest'te goruldu", segment.count("merhaba-tcp") == 2, repr(segment))
failures += check("nc yankisi: sunucu veriyi aldi ve FIN gordu", echo_log.get("data") == b"merhaba-tcp\n", repr(echo_log))

sink_thread = threading.Thread(target=sink_once)
sink_thread.start()
shell.run(f"cat /tmp/rnd.bin | nc 10.0.2.2 {SINK_PORT}".encode(), [], timeout=120)
sink_thread.join(timeout=60)
failures += check(
    "guest -> ana makine 100 KB yukleme (uzunluk ve icerik)",
    sink_log.get("data") == payload,
    f"alinan {len(sink_log.get('data', b''))} bayt",
)

# ---- pencere yönetimi ----
shell.run(
    f"wget http://10.0.2.2:{HTTP_PORT}/rnd.bin | sum -y".encode(),
    [f"bayt=100000 toplam={payload_sum}"],
    timeout=180,
)  # sum 256 baytta bir 10 ms uyur: soket alım tamponu dolar, pencere sıfırlanır ve okundukça açılır
with open(os.path.join(ROOT, "target", "rootfs", "bin", "tcc"), "rb") as handle:
    tcc = handle.read()
sink_log.clear()
sink_thread = threading.Thread(target=sink_once, args=(4,))
sink_thread.start()
shell.run(f"cat /bin/tcc | nc 10.0.2.2 {SINK_PORT}".encode(), [], timeout=180)
sink_thread.join(timeout=120)
failures += check(
    f"yavas okuyan ana makineye {len(tcc)} bayt yukleme (gonderim penceresi)",
    sink_log.get("data") == tcc,
    f"alinan {len(sink_log.get('data', b''))} bayt",
)


def counters(segment):
    match = re.search(r"yeniden_gonderim=(\d+) dusurulen=(\d+)", segment)
    return (int(match.group(1)), int(match.group(2))) if match else (-1, -1)


# ---- paket kaybı: her 7. segment düşer (gelen ve giden) ----
before = counters(shell.run(b"netdrop 7", ["yeniden_gonderim="]))
shell.run(f"wget http://10.0.2.2:{HTTP_PORT}/rnd.bin /tmp/lossy.bin".encode(), ["100000 bayt indirildi"], absent=["eksik", "hatasi"], timeout=300)
shell.run(b"sum /tmp/lossy.bin", [f"bayt=100000 toplam={payload_sum}"])
after = counters(shell.run(b"netdrop", ["yeniden_gonderim="]))
# İndirmede düşen segmentlerin yeniden gönderimini karşı taraf yapar (bizim sayacımız artmaz); burada yalnızca
# kaybın gerçekten yaşandığı ve verinin yine de doğru geldiği (sum) denetlenir. Bizim yeniden gönderimimiz yüklemede sınanır.
failures += check("kayipli indirme: segmentler dusuruldu", after[1] > before[1], f"{before} -> {after}")
sink_log.clear()
sink_thread = threading.Thread(target=sink_once)
sink_thread.start()
shell.run(f"cat /tmp/rnd.bin | nc 10.0.2.2 {SINK_PORT}".encode(), [], timeout=300)
sink_thread.join(timeout=120)
failures += check("kayipli yukleme: 100 KB eksiksiz ve dogru sirada", sink_log.get("data") == payload, f"alinan {len(sink_log.get('data', b''))} bayt")
last = counters(shell.run(b"netdrop", ["yeniden_gonderim="]))
failures += check("kayipli yukleme: yeniden gonderim sayaci artti", last[0] > after[0], f"{after} -> {last}")
shell.run(b"netdrop 0", ["yeniden_gonderim="])

# ---- ana makine -> guest: guest'te httpd ----
# httpd arka planda yazdığı satır istem satırını bölebilir; bu yüzden komut ham gönderilir, istem sonra boş satırla alınır.
shell.proc.stdin.write(b"httpd 8080 &\n")
shell.proc.stdin.flush()
shell.wait_for(rb"httpd: 8080 numarali portu dinliyorum", 20)
time.sleep(0.5)
shell.run(b"", [])


def fetch(path, timeout=60):
    client = socket.create_connection(("127.0.0.1", FORWARD_PORT), timeout=timeout)
    client.sendall(f"GET {path} HTTP/1.0\r\nHost: x\r\n\r\n".encode())
    response = b""
    while True:
        chunk = client.recv(65536)
        if not chunk:
            break
        response += chunk
    client.close()
    head, _, body = response.partition(b"\r\n\r\n")
    return head, body


start = time.time()
head, body = fetch("/bin/tcc")
elapsed = time.time() - start
failures += check(
    f"ana makine <- guest httpd: tcc ikilisi ({len(tcc)} bayt, {elapsed:.1f} sn)",
    head.startswith(b"HTTP/1.0 200") and body == tcc,
    f"{head[:40]!r} {len(body)} bayt, sha {hashlib.sha256(body).hexdigest()[:12]} beklenen {hashlib.sha256(tcc).hexdigest()[:12]}",
)
head, body = fetch("/yok/dosya")
failures += check("httpd: olmayan dosya 404", head.startswith(b"HTTP/1.0 404"), repr(head))
head, body = fetch("/../etc/passwd")
failures += check("httpd: '..' iceren yol reddedilir (400)", head.startswith(b"HTTP/1.0 400"), repr(head))
head, body = fetch("/bin/hello")
failures += check("httpd: ikinci istek de sunuldu (ardisik baglantilar)", head.startswith(b"HTTP/1.0 200") and len(body) > 0, repr(head))
# kayıplı ağ: guest her 9. segmenti düşürür; ana makine yine de tcc'yi eksiksiz almalı
shell.run(b"netdrop 9", ["yeniden_gonderim="])
head, body = fetch("/bin/tcc", timeout=240)
failures += check("httpd kayipli agda: tcc ikilisi dogru geldi", head.startswith(b"HTTP/1.0 200") and body == tcc, f"{len(body)} bayt")
shell.run(b"netdrop 0", ["yeniden_gonderim="])
head, body = fetch("/__cik")
failures += check("httpd: /__cik", body == b"tamam\n", repr(body))
time.sleep(1)
shell.run(b"", ["Bitti", "httpd 8080 &"])

shell.failures += failures
sys.exit(shell.finish())
