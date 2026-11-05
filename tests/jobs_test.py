#!/usr/bin/env python3
"""Arka plan işleri (`&`, `jobs`, `fg`), /dev/null ve WNOHANG testi. Kullanım: python3 -I tests/jobs_test.py"""
import re
import sys
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import PROMPT, Shell  # noqa: E402

shell = Shell()

# /dev
shell.run(b"ls /dev", ["null", "zero"])
segment = shell.run(b"echo gizli-metin > /dev/null", [])
if segment.count("gizli-metin") != 1:  # yalnızca yazdığımız komutun yankısı; çıktı /dev/null'a gitmeli
    shell.failures += 1
    print("[HATA] /dev/null yazilan metni yutmadi:", repr(segment))
shell.run(b"cat /dev/null | wc", ["0 0 0"])

# Arka plan işi: istem hemen döner, iş sürerken başka komut çalışır, bitince bildirilir
segment = shell.run(b"sleep 2 &", [])
first = int(re.search(r"\[(\d+)\] (\d+)", segment).group(1))
shell.run(b"jobs", [f"[{first}]", "Calisiyor", "sleep 2 &"])
shell.run(b"echo ara komut calisiyor", ["ara komut calisiyor"])
time.sleep(3)
shell.run(b"", [f"[{first}] Bitti", "sleep 2 &"])
shell.run(b"jobs", [], absent=["Calisiyor"])

# Arka plan işi terminal girişini kapmaz (stdin /dev/null): cat hemen biter
segment = shell.run(b"cat &", [])
second = int(re.search(r"\[(\d+)\]", segment).group(1))
time.sleep(0.5)
# cat /dev/null'dan hemen dosya sonu okur ve biter; bildirimi bir sonraki istemden önce gelir
# Bildirim, cat'in ne kadar çabuk bittiğine göre ya başlatma komutunun kendi istemi öncesinde ya da bir sonraki komutta çıkar; ikisi de geçerli
echoed = shell.run(b"echo girdi-hala-kabukta", ["girdi-hala-kabukta"], absent=["komut bulunamadi"])
notified = f"[{second}] Bitti" in segment + echoed and "cat &" in segment + echoed
print(("[ok]   " if notified else "[HATA] ") + "cat & bitince bildirildi", flush=True)
if not notified:
    shell.failures += 1
    print("       alinan:", repr(segment + echoed))

# kill ile arka plan işini sonlandır; durumu bildirilir
segment = shell.run(b"spin &", [])
match = re.search(r"\[(\d+)\] (\d+)", segment)
spin_job, spin_pid = int(match.group(1)), match.group(2)
shell.run(f"kill {spin_pid}".encode(), [])
time.sleep(0.5)
shell.run(b"", [f"[{spin_job}] Bitti (cikis kodu 143)", "spin &"])

# Ctrl-C ön plan grubuna gider; arka plan işleri etkilenmez
segment = shell.run(b"sleep 6 &", [])
background = int(re.search(r"\[(\d+)\]", segment).group(1))
before = len(shell.clean())
shell.proc.stdin.write(b"\x03")
shell.proc.stdin.flush()
shell.wait_for(PROMPT, 10, before)
shell.run(b"jobs", [f"[{background}]", "Calisiyor", "sleep 6 &"])

# fg: iş ön plana alınır, Ctrl-C ile durdurulur
before = len(shell.clean())
shell.proc.stdin.write(b"fg\n")
shell.proc.stdin.flush()
time.sleep(1.5)
mark = len(shell.clean())
shell.proc.stdin.write(b"\x03")
shell.proc.stdin.flush()
match = shell.wait_for(PROMPT, 10, mark)
segment = shell.clean()[before : match.end()].decode(errors="replace")
ok = "sleep 6 &" in segment and "^C" in segment and "[cikis kodu 130]" in segment
print(("[ok]   " if ok else "[HATA] ") + "fg + Ctrl-C")
if not ok:
    shell.failures += 1
    print("       alinan:", repr(segment))
shell.run(b"jobs", [], absent=["Calisiyor"])
shell.run(b"fg", ["boyle bir is yok"])

# Arka plan işleri yanlış yerde kullanılırsa
# `&` artik satir ortasinda da calisir (roadmap-3 H2): ikisi de calismali, sirasi belirsiz
mark = len(shell.clean())
shell.run(b"echo a & echo b", [], absent=["sozdizimi hatasi"])
time.sleep(0.5)  # arka plandaki echo'nun çıktısı istemden sonra da gelebilir
shell._pump(0.5)
text = shell.clean()[mark:].decode(errors="replace")
both = re.search(r"(?:\n|\$ )a\n", text) is not None and re.search(r"(?:\n|\$ )b\n", text) is not None  # arka plan çıktısı istemin hemen ardından gelebilir
print(("[ok]   " if both else "[HATA] ") + "'echo a & echo b': iki komut da calisti", flush=True)
if not both:
    shell.failures += 1
    print("       alinan:", repr(text))

sys.exit(shell.finish())
