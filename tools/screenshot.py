#!/usr/bin/env python3
"""OS'u başlatır, kabuk açılınca QEMU monitöründen tuşlar gönderir ve ekran görüntüsünü target/screen.png'ye kaydeder.
Kullanım: python3 -I tools/screenshot.py ["komut"]   (varsayılan: echo merhaba!)
Yalnızca standart kütüphaneyi kullanır (PPM -> PNG dönüşümünü kendisi yapar)."""
import os
import socket
import struct
import subprocess
import sys
import time
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TARGET = os.path.join(ROOT, "target")
SOCKET = os.path.join(TARGET, "qemu-monitor.sock")
PPM = os.path.join(TARGET, "screen.ppm")
PNG = os.path.join(TARGET, "screen.png")
LOG = os.path.join(TARGET, "screenshot.log")

# QEMU monitörünün `sendkey` adları
KEYS = {" ": "spc", "!": "shift-1", "/": "slash", "-": "minus", ".": "dot", "|": "shift-backslash", ">": "shift-dot"}


def key_name(character):
    if character in KEYS:
        return KEYS[character]
    if character.isupper():
        return "shift-" + character.lower()
    return character


def main():
    command = sys.argv[1] if len(sys.argv) > 1 else "echo merhaba!"
    for path in (SOCKET, PPM):
        if os.path.exists(path):
            os.remove(path)
    env = dict(os.environ, QEMU_EXTRA=f"-monitor unix:{SOCKET},server,nowait")
    with open(LOG, "wb") as log:
        process = subprocess.Popen(["./run.sh"], cwd=ROOT, stdout=log, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL, env=env)
        for _ in range(600):
            time.sleep(0.5)
            if b"RustOS kabugu" in open(LOG, "rb").read():
                break
        time.sleep(1.5)
        monitor = socket.socket(socket.AF_UNIX)
        monitor.connect(SOCKET)
        time.sleep(0.3)
        for character in command:
            monitor.sendall(f"sendkey {key_name(character)}\n".encode())
            time.sleep(0.25)
        monitor.sendall(b"sendkey ret\n")
        time.sleep(2)
        monitor.sendall(f"screendump {PPM}\n".encode())
        time.sleep(1.5)
        monitor.sendall(b"quit\n")
        time.sleep(0.5)
        process.wait(timeout=20)

    data = open(PPM, "rb").read()
    parts = data.split(b"\n", 3)
    width, height = map(int, parts[1].split())
    pixels = parts[3]
    rows = b"".join(b"\x00" + pixels[y * width * 3 : (y + 1) * width * 3] for y in range(height))

    def chunk(kind, payload):
        body = kind + payload
        return struct.pack(">I", len(payload)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")
    open(PNG, "wb").write(png)
    print(f"ekran goruntusu: {PNG} ({width}x{height})")


main()
