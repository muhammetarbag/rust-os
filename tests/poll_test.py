#!/usr/bin/env python3
"""poll/ppoll/select/pselect6 testi (musl ile derlenmiş `c-polldemo`):
  yerel: boru, zaman aşımları, POLLHUP/POLLERR/POLLNVAL, çok sözcüklü select kümesi, başka sürecin yazmasıyla uyanma,
         dolu boru, SIGALRM ile EINTR
  TTY:   terminalde zaman aşımı, sonra satır gelince uyanma
  TCP:   ana makine sunucusuna bağlı soket (POLLOUT, zaman aşımı, gecikmeli cevap, karşı tarafın kapatması),
         dinleyici soket + select (ana makine guest'e bağlanır)
Kullanım: python3 -I tests/poll_test.py"""
import re
import socket
import sys
import threading
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import PROMPT, Shell  # noqa: E402


def free_port():
    probe = socket.socket()
    probe.bind(("127.0.0.1", 0))
    port = probe.getsockname()[1]
    probe.close()
    return port


FORWARD_PORT = free_port()
GUEST_PORT = 9090

# Ana makine sunucusu: "ping\n" bekler, 600 ms sonra "pong\n" yollar, 300 ms sonra kapatır
server = socket.socket()
server.bind(("127.0.0.1", 0))
server.listen(2)
SERVER_PORT = server.getsockname()[1]
served = {}


def serve():
    connection, _ = server.accept()
    served["request"] = connection.recv(16)
    time.sleep(0.6)
    connection.sendall(b"pong\n")
    time.sleep(0.3)
    connection.close()


threading.Thread(target=serve, daemon=True).start()

shell = Shell(env={"QEMU_NETDEV_EXTRA": f",hostfwd=tcp:127.0.0.1:{FORWARD_PORT}-:{GUEST_PORT}"})

shell.run(b"c-polldemo", ["polldemo: tum adimlar basarili"], absent=["FAIL", "basarisiz"], timeout=90)

# ---- TTY: önce zaman aşımı, sonra satır ----
before = len(shell.clean())
shell.proc.stdin.write(b"c-polldemo tty\n")
shell.proc.stdin.flush()
shell.wait_for(rb"tty: ilk bekleme sonucu 0", 20, before)
time.sleep(0.7)  # program ikinci poll'da uyusun; veri uyku sirasinda gelmeli
shell.proc.stdin.write(b"merhaba-poll\n")
shell.proc.stdin.flush()
match = shell.wait_for(PROMPT, 20, before + 20)
segment = shell.clean()[before : match.end()].decode(errors="replace")
waited = re.search(r"tty: ikinci bekleme (\d+) ms surdu", segment)
# Veri 0.7 sn sonra gelir; poll zaman asimini (10 sn) beklemeden, hemen uyanmali
ok = "tty: ikinci bekleme sonucu 1 veri=merhaba-poll" in segment and waited is not None and int(waited.group(1)) < 3000
print(("[ok]   " if ok else "[HATA] ") + "tty: 300 ms zaman asimi, sonra satir gelince poll uyandi", flush=True)
if not ok:
    shell.failures += 1
    print("       alinan:", repr(segment))

# ---- TCP: istemci tarafı ----
shell.run(f"c-polldemo tcp 10.0.2.2 {SERVER_PORT}".encode(), ["polldemo: tum adimlar basarili"], absent=["FAIL"], timeout=60)
ok = served.get("request") == b"ping\n"
print(("[ok]   " if ok else "[HATA] ") + "tcp: ana makine sunucusu 'ping' aldi", flush=True)
if not ok:
    shell.failures += 1

# ---- TCP: dinleyici + select ----
before = len(shell.clean())
shell.proc.stdin.write(f"c-polldemo listen {GUEST_PORT}\n".encode())
shell.proc.stdin.flush()
shell.wait_for(rb"polldemo: dinliyor", 20, before)
time.sleep(0.5)  # guest poll'da uyusun
client = socket.create_connection(("127.0.0.1", FORWARD_PORT), timeout=20)
time.sleep(0.4)  # accept sonrasi select'te uyusun
client.sendall(b"hello\n")
echoed = b""
while len(echoed) < 6:
    chunk = client.recv(16)
    if not chunk:
        break
    echoed += chunk
client.close()
match = shell.wait_for(PROMPT, 30, before + 20)
segment = shell.clean()[before : match.end()].decode(errors="replace")
ok = echoed == b"hello\n" and "tum adimlar basarili" in segment and "FAIL" not in segment
print(("[ok]   " if ok else "[HATA] ") + "tcp: dinleyici poll + baglanti select + yankilama", flush=True)
if not ok:
    shell.failures += 1
    print("       yanki:", echoed, "alinan:", repr(segment))

shell.run(b"echo kabuk-saglam", ["kabuk-saglam"])
sys.exit(shell.finish())
