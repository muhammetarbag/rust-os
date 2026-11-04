#!/usr/bin/env python3
"""Kullanıcı yığını büyümesi testi (F maddesi): başlangıçta 64 KiB eşlenen yığın, sayfa hatasıyla ve çekirdeğin
kullanıcı belleğine yazmasıyla en çok 8 MiB'a büyür; sınırı aşan özyineleme SIGSEGV ile sonlanır; bellek sızmaz.
Kullanım: python3 -I tests/stack_test.py (musl kurulu olmalı)"""
import re
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Shell  # noqa: E402

failures = 0


def check(name, ok, detail=""):
    global failures
    print(("[ok]   " if ok else "[HATA] ") + name + (f"  {detail}" if detail and not ok else ""), flush=True)
    failures += 0 if ok else 1


shell = Shell()


def free_frames():
    segment = shell.run(b"free", ["bos_cerceve="])
    return int(re.search(r"bos_cerceve=(\d+)", segment).group(1))


baseline = free_frames()
shell.run(b"c-stackdemo depth 1", ["stack: 1 MiB derinlik tamam"])  # 64 KiB'in 16 kati: yigin buyumeli
shell.run(b"c-stackdemo depth 6", ["stack: 6 MiB derinlik tamam"], timeout=120)
shell.run(b"c-stackdemo buffer", ["read=3 icerik=abc"])
check("buyuyen yigin surec bitince geri verildi (sizinti yok)", free_frames() == baseline, f"{baseline} -> {free_frames()}")

segment = shell.run(b"c-stackdemo depth 12", ["sayfa hatasi", "[cikis kodu 142]"], absent=["tamam"], timeout=120)  # 8 MiB siniri asildi
shell.run(b"echo kabuk-hayatta", ["kabuk-hayatta"])
check("sinir asan ozyineleme sonrasi bellek geri verildi", free_frames() == baseline, f"{baseline} -> {free_frames()}")
shell.run(b"c-stackdemo depth 2", ["stack: 2 MiB derinlik tamam"])

shell.failures += failures
sys.exit(shell.finish())
