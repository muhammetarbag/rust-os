#!/usr/bin/env python3
"""Kabuğu seri porttan sürerek uçtan uca test eder: ./run.sh'ı başlatır, komut gönderir, çıktıyı doğrular.

Kullanım: python3 -I tests/shell_test.py
QEMU'nun isa-debug-exit çıkış kodu (code << 1) | 1 olduğundan, kabuğun `exit` ile 0 dönmesi QEMU kodu 1 demektir.
"""
import os
import re
import select
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ANSI = re.compile(rb"\x1b\[[0-9;=?]*[A-Za-z]")
PROMPT = re.compile(rb"sh:/[^\r\n$]*\$ ")

proc = subprocess.Popen(["./run.sh"], cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
buffer = b""


def pump(timeout):
    global buffer
    ready, _, _ = select.select([proc.stdout], [], [], timeout)
    if ready:
        chunk = os.read(proc.stdout.fileno(), 65536)
        if chunk:
            buffer += chunk
            return True
    return False


def wait_for(pattern, timeout, start=0):
    """`pattern` (regex, bytes) çıktıda görünene kadar bekler; eşleşmeyi döndürür."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        match = re.compile(pattern).search(ANSI.sub(b"", buffer).replace(b"\r", b""), start)
        if match:
            return match
        pump(0.2)
    print("ZAMAN ASIMI, bekleniyordu:", pattern)
    print(ANSI.sub(b"", buffer).decode(errors="replace")[-2000:])
    proc.kill()
    sys.exit(2)


def clean():
    return ANSI.sub(b"", buffer).replace(b"\r", b"")


failures = 0


def run(command, expected, absent=(), terminator=b"\n"):
    """Komutu gönderir, sonraki istem gelene kadar çıktıyı toplar ve beklenen parçaları arar."""
    global failures
    before = len(clean())
    proc.stdin.write(command + terminator)
    proc.stdin.flush()
    # Gönderdiğimiz komutun yankısından sonraki istemi bekle
    match = wait_for(rb"sh:/[^\n$]*\$ ", 20, before + len(command))
    segment = clean()[before : match.end()].decode(errors="replace")
    ok = all(text in segment for text in expected) and not any(text in segment for text in absent)
    print(("[ok]   " if ok else "[HATA] ") + repr(command.decode(errors="replace")))
    if not ok:
        failures += 1
        print("       beklenen:", expected, "yasak:", list(absent))
        print("       alinan  :", repr(segment))


print("QEMU basliyor (derleme + acilis testleri bir dakika surebilir)...")
wait_for(rb"RustOS kabugu", 240)
wait_for(rb"sh:/\$ ", 10)

run(b"echo merhaba dunya", ["merhaba dunya"])
run(b"ls /bin", ["sh\n", "ls\n", "cat\n", "grep\n", "wc\n"])
run(b"mkdir /tmp/x", [])
run(b"echo icerik > /tmp/x/f.txt", [])
run(b"cat /tmp/x/f.txt", ["icerik"])
run(b"cat /tmp/x/f.txt | wc", ["1 1 7"])
run(b"cd /tmp/x", [])
run(b"pwd", ["/tmp/x"])
run(b"ls", ["f.txt"])
run(b"echo uc >> f.txt", [])
run(b"cat f.txt", ["icerik", "uc"])
run(b"grep ic f.txt", ["icerik"], absent=["\nuc\n"])
run(b"grep uc < f.txt", ["uc"])
run(b"ls /bin | grep fs | wc", ["1 1 7"])
run(b"echo a | cat | cat | wc", ["1 1 2"])
run(b"c-hello bir iki", ["merhaba musl! argc=3", "argv[1]=bir", "argv[2]=iki", "malloc ok", "kayan nokta: 4.50"])
run(b"c-hello | grep musl | wc", ["1 3 21"])
run(b"c-sys", ["c-sys: tum adimlar basarili"])
run(b"cat /yok", ["acilamadi"])
run(b"yokkomut", ["komut bulunamadi: yokkomut", "[cikis kodu 127]"])
run(b"echoo\x7f merhaba geri-silme", ["merhaba geri-silme"])
# Ctrl-D ile dosya sonu: wc stdin'i satır satır okur
proc.stdin.write(b"wc\n")
proc.stdin.flush()
time.sleep(1)
proc.stdin.write(b"bir iki\n")
proc.stdin.flush()
time.sleep(1)
before = len(clean())
proc.stdin.write(b"\x04")
proc.stdin.flush()
match = wait_for(rb"sh:/[^\n$]*\$ ", 20, before)
segment = clean()[before : match.end()].decode(errors="replace")
ok = "1 2 8" in segment
print(("[ok]   " if ok else "[HATA] ") + "wc + Ctrl-D (dosya sonu)")
if not ok:
    failures += 1
    print("       alinan:", repr(segment))

proc.stdin.write(b"exit\n")
proc.stdin.flush()
try:
    status = proc.wait(timeout=30)
except subprocess.TimeoutExpired:
    proc.kill()
    print("[HATA] exit sonrasi QEMU kapanmadi")
    sys.exit(1)

buffer += proc.stdout.read()
shutdown = b"sistem kapatiliyor" in clean()
print(("[ok]   " if shutdown and status == 1 else "[HATA] ") + f"exit sonrasi sistem kapandi (QEMU cikis kodu {status}, beklenen 1)")
if not (shutdown and status == 1):
    failures += 1

print("\nSONUC:", "hepsi gecti" if failures == 0 else f"{failures} test basarisiz")
sys.exit(1 if failures else 0)
