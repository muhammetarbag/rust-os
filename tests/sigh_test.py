#!/usr/bin/env python3
"""Kullanıcı sinyal işleyicileri testi (musl ile derlenmiş `c-sigdemo`): rt_sigaction/rt_sigprocmask/rt_sigreturn,
SA_SIGINFO, maske, işleyici içinde kendi sinyalinin bloklanması, alarm/pause, SIGSEGV'den siglongjmp ile kurtulma,
SA_RESTART, Ctrl-C'nin yakalanması, SIGPIPE, SIGCHLD ve kesme yoluyla gelen sinyallerde yazmaçların korunması.
Kullanım: python3 -I tests/sigh_test.py (musl kurulu olmalı)"""
import re
import sys
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import PROMPT, Shell  # noqa: E402

shell = Shell()

shell.run(
    b"c-sigdemo basic",
    [
        "basic: SIGUSR1 yakalandi",
        "info: signo=12 context=var",
        "mask: bloklu iken teslim edilmedi",
        "mask: acilinca teslim edildi",
        "nested: islerken ayni sinyal bloklu=evet, sonra toplam=2",
        "ign: yok sayilan sinyal gelmedi",
    ],
    absent=["HATA"],
)
segment = shell.run(b"c-sigdemo alarm", ["iptal oncesi kalan=5", "sleep sinyalle bolundu=evet"], absent=["HATA"], timeout=60)
shell.failures += 0 if re.search(r"alarm: pause=-1 errno=EINTR sinyal=SIGALRM gecen=[12] sn", segment) else 1
if not re.search(r"alarm: pause=-1 errno=EINTR sinyal=SIGALRM gecen=[12] sn", segment):
    print("[HATA] alarm/pause satiri yok:", repr(segment))
shell.run(
    b"c-sigdemo segv",
    ["segv: yakalandi (tur 1, adres=0x10), devam ediliyor", "segv: yakalandi (tur 2, adres=0x10), devam ediliyor"],
    absent=["HATA", "sonlandirildi"],
)
shell.run(
    b"c-sigdemo restart",
    ["restart: SA_RESTART ile read=1 sinyal=geldi", "restart: SA_RESTART olmadan read=-1 errno=EINTR"],
    timeout=60,
)
shell.run(b"c-sigdemo pipe", ["pipe: write=-1 errno=EPIPE"])
shell.run(b"c-sigdemo pipe-default", ["[cikis kodu 141]"], absent=["pipe: write"])
shell.run(b"c-sigdemo chld", ["chld: SIGCHLD sayisi=1 cikis=7"])
shell.run(b"c-sigdemo preempt", ["sonuc ayni"], absent=["FARKLI"], timeout=180)

# Ctrl-C yakalanır: program ölmez, işleyici çalışır ve program devam edip biter
before = len(shell.clean())
shell.proc.stdin.write(b"c-sigdemo ctrlc\n")
shell.proc.stdin.flush()
shell.wait_for(rb"ctrlc: hazir", 20, before)
time.sleep(0.3)
mark = len(shell.clean())
shell.proc.stdin.write(b"\x03")
shell.proc.stdin.flush()
match = shell.wait_for(PROMPT, 20, mark)
segment = shell.clean()[mark : match.end()].decode(errors="replace")
ok = "ctrlc: Ctrl-C yakalandi (sinyal 2), calismaya devam" in segment and "cikis kodu 130" not in segment
print(("[ok]   " if ok else "[HATA] ") + "Ctrl-C yakalandi, program olmedi", flush=True)
if not ok:
    shell.failures += 1
    print("       alinan:", repr(segment))
shell.run(b"echo kabuk-saglam", ["kabuk-saglam"])

sys.exit(shell.finish())
