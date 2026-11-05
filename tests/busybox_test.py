#!/usr/bin/env python3
"""busybox uyumluluk testi (roadmap-3 H3). Statik musl ile derlenmiş busybox (./tools/build-busybox.sh) OS içinde çalışır:
  - tests/data/busybox.sh betiği hem ana makinede hem OS içinde `busybox ash` ile koşar (aynı ikili, aynı betik);
    ~140 satırlık çıktı (sort, sed, awk, grep, cut, tr, find, xargs, tar, diff, gzip, md5/sha256, ash dili, cp/mv/rm/ln, od, dd ...)
    satır satır karşılaştırılır
  - etkileşimli `busybox ash` (terminal): komut, aritmetik, çıkış durumu, arka plan işi
  - eksik sistem çağrısı ([ENOSYS]) yok
Kullanım: python3 -I tests/busybox_test.py"""
import os
import re
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import PROMPT, ROOT, Shell  # noqa: E402

BUSYBOX = os.path.join(ROOT, "third_party", "busybox", "busybox")
if not os.path.exists(BUSYBOX):
    print("busybox yok: once ./tools/build-musl.sh && ./tools/build-busybox.sh")
    sys.exit(2)

# ---- ana makine tarafı: beklenen çıktı ----
workdir = tempfile.mkdtemp(prefix="bbtest-")
bindir = os.path.join(workdir, "bin")
os.makedirs(bindir)
os.symlink(BUSYBOX, os.path.join(bindir, "busybox"))
hostwork = os.path.join(workdir, "work")
os.makedirs(hostwork)
host = subprocess.run(
    [BUSYBOX, "ash", os.path.join(ROOT, "tests", "data", "busybox.sh"), hostwork],
    env={"PATH": bindir + ":/usr/bin"}, capture_output=True, text=True, timeout=120,
)
expected = host.stdout.splitlines()
if host.returncode != 0 or not expected:
    print("ana makinede betik calismadi:", host.returncode, host.stderr[-500:])
    sys.exit(2)
print(f"ana makine beklenen cikti: {len(expected)} satir", flush=True)

# ---- OS tarafı ----
shell = Shell()
failures = 0


def check(name, ok, detail=""):
    global failures
    print(("[ok]   " if ok else "[HATA] ") + name, flush=True)
    if not ok:
        failures += 1
        if detail:
            print("       " + detail)


shell.run(b"mkdir /tmp/w", [])
before = len(shell.clean())
shell.proc.stdin.write(b"busybox ash /usr/share/test/busybox.sh /tmp/w\n")
shell.proc.stdin.flush()
match = shell.wait_for(PROMPT, 240, before + 10)
text = shell.clean()[before : match.end()].decode(errors="replace")
lines = text.splitlines()
# ilk satır komutun yankısı, son satır istem
actual = lines[1:-1]
code_line = [line for line in actual if line.startswith("[cikis kodu")]
actual = [line for line in actual if not line.startswith("[cikis kodu")]
diff = next((i for i in range(max(len(actual), len(expected))) if i >= len(actual) or i >= len(expected) or actual[i] != expected[i]), None)
if diff is None:
    check(f"betik ciktisi ana makineyle birebir ayni ({len(expected)} satir)", True)
else:
    context = f"satir {diff + 1}: beklenen {expected[diff] if diff < len(expected) else '<yok>'!r}, alinan {actual[diff] if diff < len(actual) else '<yok>'!r}"
    check("betik ciktisi ana makineyle ayni", False, context)
    print("       beklenen civar:", expected[max(0, diff - 3) : diff + 3])
    print("       alinan civar  :", actual[max(0, diff - 3) : diff + 4])
check("betik basariyla bitti (cikis kodu mesaji yok)", not code_line, str(code_line))

# ---- etkileşimli ash ----
def ash_send(line, pattern, timeout=30):
    mark = len(shell.clean())
    shell.proc.stdin.write(line.encode() + b"\n")
    shell.proc.stdin.flush()
    shell.wait_for(pattern, timeout, mark + len(line))
    return shell.clean()[mark:].decode(errors="replace")


shell.proc.stdin.write(b"busybox ash\n")
shell.proc.stdin.flush()
shell.wait_for(rb"built-in shell \(ash\)", 30)
out = ash_send("echo ash-$((6*7))", rb"ash-42")
check("ash: etkilesimli komut ve aritmetik", "ash-42" in out)
out = ash_send("busybox false; echo st=$?", rb"st=1")
check("ash: cikis durumu", "st=1" in out)
out = ash_send("busybox sleep 1 & echo arka-plan-basladi", rb"arka-plan-basladi")
out = ash_send("wait; echo bekledi-$?", rb"bekledi-0", 30)
check("ash: arka plan isi + wait", "bekledi-0" in out, repr(out[-200:]))
out = ash_send("echo veri | busybox cat | busybox tr a-z A-Z", rb"VERI")
check("ash: boru hatti", "VERI" in out)
out = ash_send("busybox ls /bin/c-* | busybox wc -l", rb"\d+\n# ")
check("ash: glob + applet boru hatti", re.search(r"# [3-9]\n", out) is not None, repr(out[-100:]))
shell.proc.stdin.write(b"exit\n")
shell.proc.stdin.flush()
shell.wait_for(PROMPT, 30)
check("ash'ten cikinca OS kabuguna donuldu", True)

clean = shell.clean().decode(errors="replace")
enosys = sorted(set(re.findall(r"\[ENOSYS\][^\n]*", clean)))
check("eksik sistem cagrisi yok", not enosys, "; ".join(enosys))

shell.run(b"echo kabuk-saglam", ["kabuk-saglam"])
failures += shell.failures
status = shell.finish()
sys.exit(1 if failures or status else 0)
