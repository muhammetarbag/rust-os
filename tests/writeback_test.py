#!/usr/bin/env python3
"""ext2 geri yazma önbelleği, fsync/sync ve elektrik kesintisi benzetimi (roadmap-3 H5). Her senaryo yeni bir diskle açılır; "elektrik
kesintisi" QEMU'ya SIGKILL göndermektir (guest'in tamamlanmış yazmaları ana makine önbelleğinde kalır, önbellekteki kirli bloklar kaybolur).
  A. yazma sync edilmeden güç kesilirse veri diskte YOK (geri yazma önbelleğinde bekliyordu), disk tutarlı (e2fsck temiz)
  B. `sync` sonrası güç kesilirse veri diskte VAR
  C. hiçbir şey yapılmazsa arka plan boşaltıcısı ilk kirlenmeden ~10 sn sonra yazar: 13 sn sonra güç kesilirse veri VAR
  D. temiz kapanış (`exit`) bekleyen yazmaları diske iter
  E. geri yazma + bitişik blok birleştirme: aynı kopyalama yazma-geçişliye göre ≥ 4 kat az disk yazma isteği yapar
  F. `diskstat sync` kirli blok sayısını sıfırlar; `fsync` (busybox değil, sh yerleşik değil: `sync` aracı)
Kullanım: python3 -I tests/writeback_test.py"""
import os
import re
import subprocess
import sys
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import ROOT, Shell  # noqa: E402

DISK = os.path.join(ROOT, "target", "disk.img")
failures = 0


def check(name, ok, detail=""):
    global failures
    print(("[ok]   " if ok else "[HATA] ") + name + (f"  {detail}" if detail and not ok else ""), flush=True)
    if not ok:
        failures += 1


def host_cat(path):
    result = subprocess.run(["debugfs", "-R", f"cat {path}", DISK], capture_output=True, text=True)
    return result.stdout, result.stderr


def fsck_clean():
    result = subprocess.run(["e2fsck", "-fn", DISK], capture_output=True, text=True)
    return result.returncode == 0, result.stdout[-300:]


def power_cut(shell):
    shell.proc.kill()
    shell.proc.wait()


def counters(text):
    found = re.search(r"disk_okuma=(\d+) disk_yazma=(\d+) .*?\r?\n?disk_kesme=(\d+) kirli_blok=(\d+)", text, re.S)
    return tuple(int(v) for v in found.groups()) if found else None


# ---- A. sync edilmemiş yazma güç kesilince kaybolur ----
shell = Shell(fresh_disk=True)
shell.run(b"echo veri-bir > /data/yeni.txt", [])
state = counters(shell.run(b"diskstat", ["kirli_blok="]))
check("yazma sonrasi onbellekte kirli blok var (geri yazma)", state is not None and state[3] > 0, str(state))
power_cut(shell)
content, error = host_cat("/yeni.txt")
check("A: sync'siz guc kesintisinde dosya diskte YOK", "veri-bir" not in content, content)
ok, detail = fsck_clean()
check("A: disk yine de tutarli (e2fsck temiz)", ok, detail)

# ---- B. sync sonrası güç kesilirse kalıcı ----
shell = Shell(fresh_disk=True)
shell.run(b"echo kalici-veri > /data/k.txt", [])
shell.run(b"sync", [])
state = counters(shell.run(b"diskstat", ["kirli_blok="]))
check("sync sonrasi kirli blok kalmadi", state is not None and state[3] == 0, str(state))
power_cut(shell)
content, error = host_cat("/k.txt")
check("B: sync sonrasi guc kesintisinde dosya diskte VAR", content == "kalici-veri\n", repr(content))
ok, detail = fsck_clean()
check("B: e2fsck temiz", ok, detail)

# ---- C. arka plan boşaltıcısı ----
shell = Shell(fresh_disk=True)
shell.run(b"echo bosaltici-veri > /data/b.txt", [])
started = time.time()
time.sleep(7)
mid = counters(shell.run(b"diskstat", ["kirli_blok="]))
check("7 sn sonra veri hala onbellekte (boşaltici 10 sn bekler)", mid is not None and mid[3] > 0, str(mid))
time.sleep(max(0, 14 - (time.time() - started)))
late = counters(shell.run(b"diskstat", ["kirli_blok="]))
check("14 sn sonra boşaltici yazdi (kirli blok 0)", late is not None and late[3] == 0, str(late))
power_cut(shell)
content, error = host_cat("/b.txt")
check("C: boşaltici sonrasi guc kesintisinde dosya diskte VAR", "bosaltici-veri" in content, repr(content))
ok, detail = fsck_clean()
check("C: e2fsck temiz", ok, detail)

# ---- D. temiz kapanış yazmaları iter ----
shell = Shell(fresh_disk=True)
shell.run(b"echo kapanis-verisi > /data/c.txt", [])
status = shell.finish()
content, error = host_cat("/c.txt")
check("D: `exit` ile kapanista dosya diske yazildi", content == "kapanis-verisi\n", repr(content))
ok, detail = fsck_clean()
check("D: e2fsck temiz", ok, detail)

# ---- E/F. birleştirme ve istek sayısı ----
shell = Shell(fresh_disk=True)
shell.run(b"diskstat reset", [])
shell.run(b"cp /bin/tcc /data/wb", [])
shell.run(b"sync", [])
writeback = counters(shell.run(b"diskstat reset", ["kirli_blok="]))
shell.run(b"diskstat wthrough", [])
shell.run(b"cp /bin/tcc /data/wt", [])
through = counters(shell.run(b"diskstat reset", ["kirli_blok="]))
shell.run(b"diskstat wback", [])
check(f"E: geri yazma ({writeback[1]} yazma istegi) yazma-gecisliden ({through[1]}) >= 4 kat az", writeback[1] * 4 <= through[1], f"{writeback} {through}")
shell.run(b"sum /data/wb", ["bayt=434528 toplam=38903466"])
shell.run(b"sum /data/wt", ["bayt=434528 toplam=38903466"])
# Önbellek (1 MiB) sığmayacak kadar büyük yazma: kirli bloklar atılırken diske yazılmalı (kaybolmamalı)
shell.run(b"busybox cat /bin/tcc /bin/tcc /bin/tcc /bin/tcc /bin/tcc /bin/tcc /bin/tcc > /data/big7", [], timeout=120)
shell.run(b"sync", [], timeout=60)
shell.run(b"diskstat clear", [])  # önbelleği boşalt: aşağıdaki okuma diskten gelir
shell.run(b"sum /data/big7", [f"bayt={7 * 434528} toplam={7 * 38903466}"], timeout=120)
status = shell.finish()
ok, detail = fsck_clean()
check("E: kopyalar ve 3 MiB'lik dosya dogru (atilan kirli bloklar yazildi) ve e2fsck temiz", ok, detail)

sys.exit(1 if failures or status else 0)
