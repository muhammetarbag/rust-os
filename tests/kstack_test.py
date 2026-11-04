#!/usr/bin/env python3
"""Çekirdek yığını koruma sayfası testi (F maddesi): normal kullanımda yığın sağlam; taşma sessiz bellek bozulması
yerine "KERNEL YIGINI TASTI" mesajıyla durur. Kullanım: python3 -I tests/kstack_test.py"""
import sys
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Shell  # noqa: E402

shell = Shell()
# 40000 bayt: 64 KiB'lik yığının içinde kalır (koruma sayfasına girmez), sorunsuz döner
shell.run(b"kstack 40000", ["40000 bayt cekirdek yigini kullanildi"], absent=["TASTI"])
shell.run(b"echo yigin-saglam", ["yigin-saglam"])

before = len(shell.clean())
shell.proc.stdin.write(b"kstack\n")
shell.proc.stdin.flush()
shell.wait_for(rb"KERNEL YIGINI TASTI", 30, before)
time.sleep(0.5)
shell._pump(0.5)
text = shell.clean()[before:].decode(errors="replace")
ok = "PANIC: " in text and "KERNEL YIGINI TASTI: yigin koruma sayfasina" in text and "kstack: 0 bayt" not in text
print(("[ok]   " if ok else "[HATA] ") + "taşan çekirdek yığını koruma sayfasında yakalandı ve açık mesajla durdu", flush=True)
if not ok:
    print("       alinan:", repr(text[-600:]))
shell.proc.kill()
sys.exit(0 if ok else 1)
