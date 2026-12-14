#!/usr/bin/env python3
"""TTY termios, VMIN/VTIME, PTY ioctls, poll hangup, stty and vi smoke test."""
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import PROMPT, Shell  # noqa: E402

shell = Shell()
shell.run(b"c-ttydemo", ["ttydemo: termios + PTY + poll + winsize OK"], timeout=30)
shell.run(b"busybox stty -a", ["icanon", "echo"], timeout=15)
shell.run(b"busybox printf '\\033[31mANSI\\033[0m\\033[2;3Hcursor\\033[?25l\\033[?25h\\n'", ["ANSI", "cursor"])
before = len(shell.clean())
shell.proc.stdin.write(b"c-ttydemo raw\n")
shell.proc.stdin.flush()
shell.wait_for(rb"raw-ready", 10, before)
shell.proc.stdin.write(b"Z")
shell.proc.stdin.flush()
match = shell.wait_for(PROMPT, 10, before)
segment = shell.clean()[before : match.end()].decode(errors="replace")
ok = "raw-read=Z" in segment
print(("[ok]   " if ok else "[HATA] ") + "ham kip tek karakteri Enter beklemeden okudu", flush=True)
if not ok:
    shell.failures += 1
    print("       alinan:", repr(segment))
shell.run(b": > /tmp/vi-test", [])
shell.run(b"c-ttydemo vi", ["ttydemo: busybox vi PTY edit/save OK"], timeout=20)
shell.run(b"cat /tmp/vi-test", ["hello"])
shell.run(b"echo kabuk-saglam", ["kabuk-saglam"])
sys.exit(shell.finish())
