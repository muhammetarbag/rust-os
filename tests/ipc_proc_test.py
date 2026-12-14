#!/usr/bin/env python3
"""I3 kabul testi: /proc, busybox ps, AF_UNIX ve epoll."""
import re
import socket
import sys
import threading
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Shell  # noqa: E402


server = socket.socket()
server.bind(("127.0.0.1", 0))
server.listen(1)
server_port = server.getsockname()[1]
server_received = {}


def serve():
    connection, _ = server.accept()
    server_received["request"] = connection.recv(64)
    time.sleep(0.2)
    connection.sendall(b"bir\n")
    time.sleep(0.2)
    connection.sendall(b"iki\n")
    connection.close()


threading.Thread(target=serve, daemon=True).start()
shell = Shell()

shell.run(b"ls /proc", ["meminfo", "uptime", "cpuinfo", "mounts", "self"])
segment = shell.run(b"cat /proc/meminfo", ["MemTotal:", "MemFree:"])
total = re.search(r"MemTotal:\s+(\d+) kB", segment)
if total is None or int(total.group(1)) <= 0:
    shell.failures += 1
    print("[HATA] /proc/meminfo MemTotal pozitif")
else:
    print("[ok]   /proc/meminfo MemTotal pozitif")

segment = shell.run(b"cat /proc/uptime", [])
if not any(re.fullmatch(r"\d+\.\d\d \d+\.\d\d", line.strip()) for line in segment.splitlines()):
    shell.failures += 1
    print("[HATA] /proc/uptime iki alanlı")
else:
    print("[ok]   /proc/uptime iki alanlı")

shell.run(b"cat /proc/cpuinfo", ["processor", "vendor_id"])
shell.run(b"cat /proc/mounts", ["proc /proc proc rw 0 0"])
shell.run(b"c-ipcdemo proc", ["proc: ok=8"])

segment = shell.run(b"busybox ps", ["PID", "VSZ", "STAT"])
process_lines = [line for line in segment.splitlines() if re.match(r"\s*\d+\s", line)]
if len(process_lines) < 2:
    shell.failures += 1
    print(f"[HATA] busybox ps en az iki süreç listeler ({len(process_lines)})")
else:
    print(f"[ok]   busybox ps süreç sayısı {len(process_lines)}")

segment = shell.run(b"c-ipcdemo hold 3 &", [])
match = re.search(r"\[(\d+)\]\s+(\d+)", segment)
if match is None:
    shell.failures += 1
    print("[HATA] arka plan sürecinin PID'i alındı")
else:
    pid = match.group(2)
    shell.run(f"busybox ps | grep {pid}".encode(), ["c-ipcdemo"])
    shell.run(f"cat /proc/{pid}/cmdline".encode(), ["c-ipcdemo"])
    shell.run(f"cat /proc/{pid}/maps".encode(), ["r-xp", "rw-p"])

for command, expected in [
    (b"c-ipcdemo pair", ["pair: cift_yon=1 eof=1"]),
    (b"c-ipcdemo unix_stream", ["unix-stream: akis=1 eof=1 shutdown=1"]),
    (b"c-ipcdemo unix_dgram", ["unix-dgram: adet=5 sira=1"]),
    (b"c-ipcdemo eof_epipe", ["epipe: epipe=1 eof=1"]),
    (b"c-ipcdemo epoll_lt", ["epoll-lt: ok=1"]),
    (b"c-ipcdemo epoll_et", ["epoll-et: ok=1"]),
    (b"c-ipcdemo epoll_unix", ["epoll-unix: et=1 oneshot=1"]),
]:
    shell.run(command, expected)

shell.run(f"c-ipcdemo epoll_tcp 10.0.2.2 {server_port}".encode(), ["epoll-tcp: ok=1"], timeout=60)
if server_received.get("request") != b"hello\n":
    shell.failures += 1
    print("[HATA] ana makine TCP sunucusu isteği aldı")
else:
    print("[ok]   ana makine TCP sunucusu isteği aldı")

shell.run(b"echo kabuk-saglam", ["kabuk-saglam"])
sys.exit(shell.finish())
