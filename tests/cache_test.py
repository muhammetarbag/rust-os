#!/usr/bin/env python3
"""ext2 blok önbelleği testi (E maddesi): aynı iş yükü önbellek kapalıyken ve açıkken koşturulur, aygıta giden disk
okuma istekleri `diskstat` sayaçlarıyla karşılaştırılır (açıkken en az yarısı); yazma tutarlılığı (silinip yeniden
ayrılan bloklar, kısaltma/uzatma, önbellek kapalıyken yapılan yazma) sum ile denetlenir; sonunda ana makinede e2fsck.
Kullanım: python3 -I tests/cache_test.py (diski sıfırlar)"""
import os
import re
import subprocess
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import ROOT, Shell  # noqa: E402

DISK = os.path.join(ROOT, "target", "disk.img")
failures = 0


def check(name, ok, detail=""):
    global failures
    print(("[ok]   " if ok else "[HATA] ") + name + (f"  {detail}" if detail and not ok else ""), flush=True)
    failures += 0 if ok else 1


shell = Shell(fresh_disk=True)


def run(command, expected=(), absent=(), timeout=120):
    return shell.run(command.encode(), list(expected), absent=list(absent), timeout=timeout)


def stats(command="diskstat"):
    segment = run(command)
    match = re.search(r"disk_okuma=(\d+) disk_yazma=(\d+) onbellek_isabet=(\d+) onbellek_kacirma=(\d+)", segment)
    assert match, segment
    return tuple(int(group) for group in match.groups())


def host_sum(path):
    with open(os.path.join(ROOT, "target", "rootfs", "bin", path), "rb") as handle:
        data = handle.read()
    return len(data), sum(data), data


size_tcc, sum_tcc, tcc = host_sum("tcc")
size_sh, sum_sh, sh = host_sum("sh")

run("cp /bin/tcc /data/big")
run("echo ilk > /data/kucuk1")
run("echo ikinci > /data/kucuk2")
run("sum /data/big", [f"bayt={size_tcc} toplam={sum_tcc}"])


def workload():
    """Aynı büyük dosyayı üç kez, dizini üç kez okur."""
    for _ in range(2):
        run("sum /data/big", [f"bayt={size_tcc} toplam={sum_tcc}"])
        run("ls -l /data", ["big", "kucuk1", "kucuk2"])
    run("cat /data/big | sum", [f"bayt={size_tcc} toplam={sum_tcc}"])


# ---- önbellek kapalı (taban çizgisi) ----
run("diskstat off")
run("diskstat reset")
workload()
off = stats()
print(f"       onbellek kapali: {off}", flush=True)

# ---- önbellek açık, soğuk başlangıç ----
run("diskstat on")
run("diskstat clear")
run("diskstat reset")
workload()
on = stats()
print(f"       onbellek acik  : {on}", flush=True)

check("kapaliyken onbellek sayaclari hareketsiz", off[2] == 0 and off[3] == 0, repr(off))
check("acikken isabet var", on[2] > 0 and on[2] > on[3], repr(on))
check(f"ayni is yuku: disk okuma istegi yarisindan az ({on[0]} < {off[0]} / 2)", on[0] * 2 < off[0], f"acik {on[0]} kapali {off[0]}")
check("onbellek yazmalari azaltmaz (yazma-gecisli); okuma is yukunde yazma yok", on[1] == 0 and off[1] == 0, f"{on[1]} {off[1]}")

# ---- yazma tutarlılığı: silinip yeniden ayrılan bloklar bayat görünmemeli ----
run("cp /bin/tcc /data/a")
run("sum /data/a", [f"bayt={size_tcc} toplam={sum_tcc}"])
run("echo kisa > /data/a")
run("sum /data/a", [f"bayt=5 toplam={sum(b'kisa' + b'\n')}"])
run("cp /bin/sh /data/a")  # serbest kalan bloklar yeniden kullanilir
run("sum /data/a", [f"bayt={size_sh} toplam={sum_sh}"])
run("truncate -s 100 /data/a")
run("truncate -s 5000 /data/a")
run("sum /data/a", [f"bayt=5000 toplam={sum(sh[:100])}"])  # ilk 100 bayt asil, kalan sifir
run("rm /data/a")
run("echo yeni > /data/a")
run("sum /data/a", [f"bayt=5 toplam={sum(b'yeni' + b'\n')}"])

# ---- onbellek kapalıyken yapılan yazma, açılınca bayat okunmamalı ----
run("cat /data/kucuk1", ["ilk"])  # onbelleğe girer
run("diskstat off")
run("echo degisti > /data/kucuk1")
run("diskstat on")
segment = run("cat /data/kucuk1", ["degisti"])
check("kapaliyken yazilan veri acilinca dogru okundu (bayat degil)", "ilk" not in segment.replace("cat /data/kucuk1", ""), repr(segment))

# ---- dizin islemleri onbellekle tutarli ----
run("mkdir /data/d")
run("mv /data/kucuk2 /data/d/k2")
run("ls /data/d", ["k2"])
run("ls /data", absent=["kucuk2"])
run("mv /data/d /data/e")
run("ls /data/e", ["k2"])
run("cat /data/e/k2", ["ikinci"])

code = shell.finish()

# ---- ana makinede: yazma-gecisli onbellek diski her an tutarli birakir ----
result = subprocess.run(["e2fsck", "-fn", DISK], capture_output=True, text=True)
check("e2fsck temiz (onbellekli calisma sonrasi)", result.returncode == 0, result.stdout + result.stderr)


def debugfs(command):
    return subprocess.run(["debugfs", "-R", command, DISK], capture_output=True).stdout


check("debugfs: /big diskte bire bir ayni", debugfs("cat /big") == tcc)
check("debugfs: /kucuk1 degisen icerik diskte", debugfs("cat /kucuk1") == b"degisti\n")
check("debugfs: /e/k2 tasinmis", debugfs("cat /e/k2") == b"ikinci\n")
check("debugfs: /a son icerik", debugfs("cat /a") == b"yeni\n")

sys.exit(1 if failures or code else 0)
