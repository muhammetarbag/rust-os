#!/usr/bin/env python3
"""I4 acceptance: musl pthread clone, TLS, futex, join and SMP."""
import re
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Shell  # noqa: E402

shell = Shell(env={"QEMU_EXTRA": "-smp 2"})

shell.run(b"c-pthreaddemo ids", ["ids: pid=", "tidler=4"], absent=["FAIL"])
shell.run(b"c-pthreaddemo tls", ["tls: hepsi_kendi=1"], absent=["FAIL"], timeout=60)
shell.run(b"c-pthreaddemo mutex", ["mutex: toplam=1000000"], absent=["FAIL"], timeout=120)
shell.run(b"c-pthreaddemo cond", ["cond: tuketilen=5000 toplam=12502500"], absent=["FAIL"], timeout=120)
shell.run(b"c-pthreaddemo join", ["join: degerler=10,20,30,40"], absent=["FAIL"], timeout=60)
shell.run(b"c-pthreaddemo fd", ["fd: paylasim=1"], absent=["FAIL"], timeout=60)
shell.run(b"c-pthreaddemo fs", ["fs: paylasim=1"], absent=["FAIL"], timeout=60)
shell.run(b"c-pthreaddemo requeue", ["requeue: tasinan=2 uyandirilan=2"], absent=["FAIL"], timeout=60)
shell.run(b"c-pthreaddemo futex", ["futex: mismatch=1 timeout=1"], absent=["FAIL"], timeout=60)
shell.run(b"c-pthreaddemo signal", ["signal: thread=1"], absent=["FAIL"], timeout=60)
segment = shell.run(b"c-pthreaddemo smp", ["smp: cpucesitliligi="], absent=["FAIL"], timeout=120)
match = re.search(r"cpucesitliligi=(\d+)", segment)
if match is None or int(match.group(1)) < 2:
    print("[HATA] iki CPU'da paralel calisma dogrulanamadi")
    shell.failures += 1
shell.run(b"c-pthreaddemo stress", ["stress: tutarli=1"], absent=["FAIL"], timeout=180)

shell.run(b"echo kabuk-saglam", ["kabuk-saglam"])
sys.exit(shell.finish())
