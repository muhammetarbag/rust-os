#!/usr/bin/env python3
"""Kabukta Ctrl-C ile sinyal testi: uyuyan, kullanıcı modunda dönen ve borulu süreçler Ctrl-C ile durur,
kabuk kendisi ölmez. Kullanım: python3 -I tests/signal_test.py"""
import sys
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import PROMPT, Shell  # noqa: E402

shell = Shell()


def interrupt(command, started_marker, expected):
    """Uzun süren komutu başlatır, Ctrl-C gönderir ve istemin çabucak geri geldiğini denetler."""
    before = len(shell.clean())
    shell.proc.stdin.write(command + b"\n")
    shell.proc.stdin.flush()
    if started_marker:
        shell.wait_for(started_marker, 20, before)
    time.sleep(1.5)
    sent = time.time()
    mark = len(shell.clean())
    shell.proc.stdin.write(b"\x03")
    shell.proc.stdin.flush()
    match = shell.wait_for(PROMPT, 15, mark)
    elapsed = time.time() - sent
    segment = shell.clean()[mark : match.end()].decode(errors="replace")
    ok = all(text in segment for text in expected) and elapsed < 10
    print(("[ok]   " if ok else "[HATA] ") + f"Ctrl-C: {command.decode()} ({elapsed:.1f} sn)", flush=True)
    if not ok:
        shell.failures += 1
        print("       beklenen:", expected, "alinan:", repr(segment))


interrupt(b"sleep 60", None, ["^C", "[cikis kodu 130]"])
interrupt(b"spin", rb"spin: donuyorum", ["^C", "[cikis kodu 130]"])
interrupt(b"spin | cat", rb"spin: donuyorum", ["^C", "[cikis kodu 130]"])
interrupt(b"c-hello | sleep 60", None, ["^C", "[cikis kodu 130]"])

# Ctrl-C boş istemde kabuğu öldürmez, yazılan satırı iptal eder
before = len(shell.clean())
shell.proc.stdin.write(b"yarim komut\x03")
shell.proc.stdin.flush()
shell.wait_for(PROMPT, 10, before)
shell.run(b"echo kabuk hala yasiyor", ["kabuk hala yasiyor"], absent=["komut bulunamadi"])

# kill programı: olmayan sürece hata
shell.run(b"kill 99999", ["gonderilemedi"])
shell.run(b"sleep 1", [], timeout=10)

sys.exit(shell.finish())
