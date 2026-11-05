#!/usr/bin/env python3
"""OS içinde C derleyicisini (tcc) çalıştırıp derlenen programı koşturan uçtan uca test.
Önce ./tools/build-musl.sh ve ./tools/build-tcc.sh çalıştırılmış olmalı.
Kullanım: python3 -I tests/tcc_test.py
"""
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Shell  # noqa: E402

shell = Shell()

shell.run(b"ls /usr/include", ["stdio.h", "stdlib.h"])
shell.run(b"ls /usr/lib", ["libc.a", "crt1.o"])
shell.run(b"ls /usr/share/src", ["hi.c"])

# 1) Hazır bir C kaynağını OS içinde derle ve çalıştır (stdio.h, string.h, özyineleme, printf)
shell.run(b"tcc -static -o /tmp/hi /usr/share/src/hi.c", [], absent=["error", "hata", "ENOSYS"], timeout=180)
shell.run(b"ls /tmp", ["hi"])
shell.run(b"/tmp/hi gunes", ["derleyici calisti: merhaba gunes (fib(20)=6765, uzunluk=5)", "[cikis kodu 7]"])

# 2) Kabukta yazılan bir kaynağı derle (echo ile dosyaya yaz)
shell.run(b"echo 'int main(){return 3;}' > /tmp/t.c", [])
shell.run(b"cat /tmp/t.c", ["int main(){return 3;}"])
shell.run(b"tcc -static -o /tmp/t /tmp/t.c", [], absent=["error", "ENOSYS"], timeout=120)
shell.run(b"/tmp/t", ["[cikis kodu 3]"])

# 3) Derlenen programı yeniden derle: çıktı ikilisi, tcc'nin ürettiği başka bir ELF ile aynı yoldan çalışır
shell.run(b"tcc -static -o /tmp/hi2 /usr/share/src/hi.c", [], absent=["error", "ENOSYS"], timeout=120)
shell.run(b"/tmp/hi2 ikinci", ["merhaba ikinci", "[cikis kodu 7]"])

sys.exit(shell.finish())
