#!/usr/bin/env python3
"""Disk kesmesi testi (roadmap-3 H5): virtio-blk tamamlanması kesmeyle bildirilir ve bekleyen görev uyur.
  - her disk isteği için bir kesme gelir (sayaç farkı, istek sayısıyla birebir)
  - disk G/Ç'si sırasında CPU başka işe gider: `iowork` (çocuk diske yazar, ebeveyn sayar) kesme kipinde CPU'nun çoğunu alır,
    yoklama kipinde (`diskstat poll`, eski davranış) çok azını alır
  - yazılan veri doğru (sum) ve ana makinede e2fsck temiz
Kullanım: python3 -I tests/diskirq_test.py"""
import os
import re
import subprocess
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import ROOT, Shell  # noqa: E402

failures = 0


def check(name, ok, detail=""):
    global failures
    print(("[ok]   " if ok else "[HATA] ") + name + (f"  {detail}" if detail and not ok else ""), flush=True)
    if not ok:
        failures += 1


shell = Shell(fresh_disk=True)


def counters(segment):
    found = re.search(r"disk_okuma=(\d+) disk_yazma=(\d+) .*?\r?\n?disk_kesme=(\d+)", segment, re.S)
    return tuple(int(v) for v in found.groups()) if found else None


# ---- her istek için bir kesme ----
# Geri yazma önbelleği yazmaları toplar; burada her yazma isteğini ayrı ayrı görmek için `sync` ve okumalar için önbellek boşaltılır.
shell.run(b"diskstat clear", ["disk_kesme="])
before = counters(shell.run(b"diskstat reset", ["disk_kesme="]))
shell.run(b"cp /bin/tcc /data/t", [])
shell.run(b"sync", [])
shell.run(b"diskstat clear", [])
shell.run(b"sum /data/t", ["bayt=434528"])
after = counters(shell.run(b"diskstat", ["disk_kesme="]))
requests = after[0] + after[1]
interrupts = after[2] - before[2]
check(f"her disk istegi icin bir kesme geldi ({requests} istek, {interrupts} kesme)", requests > 400 and abs(interrupts - requests) <= 4, f"{before} -> {after}")


# ---- G/Ç sırasında CPU başka işe gider ----
def share(command):
    segment = shell.run(command, ["iowork: cocuk cikis=0"], timeout=120)
    found = re.search(r"sure=(\d+) ms cpu_payi=(\d+)%", segment)
    return int(found.group(2)) if found else None


shell.run(b"diskstat wthrough", [])  # her yazma diske gitsin (geri yazma G/Ç bekleyişini gizlerdi)
irq_share = share(b"iowork 256")
shell.run(b"sum /data/iowork.bin", ["bayt=262144 toplam=23592960"])  # 256 KiB x 0x5A
shell.run(b"diskstat poll", [])
poll_share = share(b"iowork 256")
shell.run(b"diskstat irq", [])
shell.run(b"diskstat wback", [])
check(f"kesme kipinde ebeveyn CPU'nun cogunu aldi (%{irq_share} >= %55)", irq_share is not None and irq_share >= 55)
check(f"yoklama kipinde (eski davranis) cok azini aldi (%{poll_share} <= %40)", poll_share is not None and poll_share <= 40)
check("kesme kipi yoklamadan en az 2 kat fazla CPU birakti", irq_share is not None and poll_share is not None and irq_share >= 2 * poll_share)

status = shell.finish()

# ---- ana makinede disk bütünlüğü ----
disk = os.path.join(ROOT, "target", "disk.img")
fsck = subprocess.run(["e2fsck", "-fn", disk], capture_output=True, text=True)
check("e2fsck temiz", fsck.returncode == 0, fsck.stdout[-300:])
sys.exit(1 if failures or status else 0)
