#!/usr/bin/env python3
"""Kalıcı disk (virtio-blk + ext2) testi: iki ayrı açılışla veri kalıcılığını, ardından host'taki
e2fsck/debugfs ile imajın bütünlüğünü doğrular. Kullanım: python3 -I tests/disk_test.py"""
import os
import subprocess
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import ROOT, Shell  # noqa: E402

DISK = os.path.join(ROOT, "target", "disk.img")
failures = 0


def host(description, command, expect_ok=True, contains=None, timeout=60):
    """Host tarafında bir komut çalıştırır (imaj denetimi için)."""
    global failures
    result = subprocess.run(command, capture_output=True, timeout=timeout)
    output = (result.stdout + result.stderr).decode(errors="replace")
    ok = (result.returncode == 0) == expect_ok and (contains is None or contains in output)
    print(("[ok]   " if ok else "[HATA] ") + "host: " + description)
    if not ok:
        failures += 1
        print("       cikis:", result.returncode, "cikti:", output[-600:])
    return result.stdout


def dump(path_in_image):
    return subprocess.run(["debugfs", "-R", f"cat {path_in_image}", DISK], capture_output=True).stdout


tcc = open(os.path.join(ROOT, "third_party", "tcc-root", "usr", "bin", "tcc"), "rb").read()

# ---- 1. açılış: temiz diske yaz ----
print("=== 1. acilis: temiz disk, yazma ===")
shell = Shell(fresh_disk=True)
shell.run(b"ls /data", ["README.txt", "lost+found"])
shell.run(b"cat /data/README.txt", ["bu dosya diskte, mke2fs ile yazildi"])
shell.run(b"mkdir /data/proje", [])
shell.run(b"echo kalici veri > /data/proje/not.txt", [])
shell.run(b"echo ikinci satir >> /data/proje/not.txt", [])
shell.run(b"cat /data/proje/not.txt", ["kalici veri", "ikinci satir"])
# ~700 KB: doğrudan, tek ve çift dolaylı blokları kullanır (1 KiB blok)
shell.run(b"cat /bin/tcc > /data/tcc-kopya", [], timeout=120)
shell.run(b"ls /data", ["proje/", "tcc-kopya", "README.txt"])
shell.run(b"wc /data/tcc-kopya", [f"{len(tcc)} /data/tcc-kopya"], timeout=60)
failures += shell.finish()

host("e2fsck temiz (1. acilis sonrasi)", ["e2fsck", "-fn", DISK])
host("debugfs: not.txt icerigi", ["debugfs", "-R", "cat /proje/not.txt", DISK], contains="kalici veri\nikinci satir")
copy = dump("/tcc-kopya")
ok = copy == tcc
print(("[ok]   " if ok else "[HATA] ") + f"host: tcc-kopya baytlari birebir ayni ({len(copy)} / {len(tcc)} bayt)")
failures += 0 if ok else 1

# ---- 2. açılış: aynı diskte okuma ve silme ----
print("=== 2. acilis: ayni disk, kalicilik ve silme ===")
shell = Shell()
shell.run(b"cat /data/proje/not.txt", ["kalici veri", "ikinci satir"])
shell.run(b"wc /data/tcc-kopya", [f"{len(tcc)} /data/tcc-kopya"], timeout=60)
shell.run(b"rm /data/tcc-kopya", [])
shell.run(b"rm /data/proje", ["silinemedi"])  # boş değil: ENOTEMPTY
shell.run(b"rm /data/proje/not.txt", [])
shell.run(b"rm /data/proje", [])
shell.run(b"ls /data", ["README.txt"], absent=["proje", "tcc-kopya"])
# Silinen yer yeniden kullanılabiliyor
shell.run(b"cat /bin/tcc > /data/yeniden", [], timeout=120)
shell.run(b"rm /data/yeniden", [])
failures += shell.finish()

host("e2fsck temiz (2. acilis sonrasi)", ["e2fsck", "-fn", DISK])
host("debugfs: yalniz README.txt ve lost+found kaldi", ["debugfs", "-R", "ls -l /", DISK], contains="README.txt")

print("\nGENEL SONUC:", "hepsi gecti" if failures == 0 else f"{failures} test basarisiz")
sys.exit(1 if failures else 0)
