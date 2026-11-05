#!/usr/bin/env python3
"""Kabuk betik dili testi: tırnaklar, değişkenler, $?, ;, &&, ||, $(...), glob, test/[ ], if/for/while/until, break/continue,
çok satırlı giriş, betik dosyası, #! satırı, sh -c, argümanlar ($1 $# "$@" shift), read.
Terminal komutu geri yazdığı için beklenen metinler komutun kendisinde GEÇMEYECEK şekilde seçilir (değişkenlerle dolaylı).
Kullanım: python3 -I tests/script_test.py"""
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import PROMPT, Shell  # noqa: E402

shell = Shell()
run = shell.run


def run_lines(lines, expected, absent=(), timeout=30):
    """Birden çok satırı art arda yollar (devam istemi `> ` beklenir), sonra normal istemi bekler."""
    before = len(shell.clean())
    for line in lines:
        shell.proc.stdin.write(line + b"\n")
        shell.proc.stdin.flush()
    match = shell.wait_for(PROMPT, timeout, before + sum(len(line) for line in lines))
    segment = shell.clean()[before : match.end()].decode(errors="replace")
    ok = all(text in segment for text in expected) and not any(text in segment for text in absent)
    print(("[ok]   " if ok else "[HATA] ") + repr(b" / ".join(lines).decode(errors="replace")), flush=True)
    if not ok:
        shell.failures += 1
        print("       beklenen:", expected, "yasak:", list(absent))
        print("       alinan  :", repr(segment))
    return segment


# ---- tırnaklar ve değişkenler ----
run(b"echo 'a   b' | wc", ["1 2 6"])
run(b"echo a   b | wc", ["1 2 4"])
run(b'echo "x  y" z | wc', ["1 3 7"])  # tirnakli bosluklar korunur: 7 bayt (tirnaksiz 6)
run(b"A=ok", [])
run(b"N=never", [])
run(b"echo $A world", ["ok world"])
run(b"echo ${A}s", ["oks"])
run(b'echo "[$A]"', ["[ok]"])
run(b"echo '$A' | wc", ["1 1 3"])  # tek tırnak: genişletme yok -> "$A\n" = 3 bayt
run(b'echo \\$A | wc', ["1 1 3"])  # ters bölü ile kaçış
run(b"echo $UNSET_X end | wc", ["1 1 4"])  # tanımsız değişken boş sözcük -> yalnızca "end"
run(b'echo "$UNSET_X" end | wc', ["1 1 5"])  # çift tırnaklı boş sözcük korunur: " end" (5 bayt, tırnaksızda 4)

# ---- çıkış durumu, ; && || ----
run(b"true; echo st=$?", ["st=0"])
run(b"false; echo st=$?", ["st=1"])
run(b"yokkomut; echo st=$?", ["st=127"])
run(b"echo p${A}; echo q${A}", ["pok", "qok"])
run(b"true && echo ${A}-and", ["ok-and"])
run(b"false && echo $N", [], absent=["never"])
run(b"false || echo ${A}-or", ["ok-or"])
run(b"true || echo $N", [], absent=["never"])
run(b"false && echo $N || echo ${A}-chain", ["ok-chain"], absent=["never"])
run(b"echo ${A}-bg & sleep 1; echo ${A}-fg", ["ok-fg", "ok-bg"])

# ---- komut yerine koyma ----
run(b"echo [$(echo ${A}${A})]", ["[okok]"])
run(b'Y=$(echo ${A}12); echo "<$Y>"', ["<ok12>"])
run(b"echo $(echo $(echo ${A}deep))", ["okdeep"])
run(b'echo "$(echo a;echo b)" | wc', ["2 2 4"])
run(b"for w in $(echo p q r); do echo w${w}; done", ["wp", "wq", "wr"])

# ---- glob ----
run(b"mkdir /tmp/g", [])
run(b"echo 1 > /tmp/g/a.txt; echo 2 > /tmp/g/b.txt; echo 3 > /tmp/g/c.log; echo 4 > /tmp/g/.hidden", [])
run(b"echo /tmp/g/*.txt", ["/tmp/g/a.txt /tmp/g/b.txt"])
run(b"echo /tmp/g/?.log", ["/tmp/g/c.log"])
run(b"echo /tmp/g/[ab].txt", ["/tmp/g/a.txt /tmp/g/b.txt"])
run(b"echo /tmp/g/[!a].txt", ["/tmp/g/b.txt"])
run(b"echo /tmp/g/*.zzz | wc", ["1 1 13"])  # eşleşme yok: desen olduğu gibi kalır
run(b'echo "/tmp/g/*.txt" | wc', ["1 1 13"])  # tırnaklı: genişlemez
run(b"cd /tmp/g; echo * | wc", ["1 3 18"])  # gizli dosya dahil olsaydi 4 sozcuk olurdu
run(b"echo *", ["a.txt b.txt c.log"])
run(b"echo .h*", [".hidden"])
run(b"for f in /tmp/g/*.txt; do echo f=${f}; done", ["f=/tmp/g/a.txt", "f=/tmp/g/b.txt"])
run(b"cd /; for f in /bin/c-*; do echo cc-${f}; done", ["cc-/bin/c-hello"])

# ---- test / [ ] ve if ----
run(b"if test -f /tmp/g/a.txt; then echo ${A}-exists; else echo $N; fi", ["ok-exists"], absent=["never"])
run(b"if [ -d /tmp/g ]; then echo ${A}-dir; fi", ["ok-dir"])
run(b"if [ -f /tmp/g/nope ]; then echo $N; else echo ${A}-else; fi", ["ok-else"], absent=["never"])
run(b"if [ 3 -lt 5 ]; then echo ${A}-lt; fi", ["ok-lt"])
run(b"if [ 7 -lt 5 ]; then echo $N; elif [ 7 -gt 5 ]; then echo ${A}-elif; else echo $N; fi", ["ok-elif"], absent=["never"])
run(b'[ "a" = "b" ] || echo ${A}-neq', ["ok-neq"])
run(b'[ -n "$A" ] && echo ${A}-nonempty', ["ok-nonempty"])
run(b'[ -z "$UNSET_X" ] && echo ${A}-empty', ["ok-empty"])
run(b"[ ! -f /tmp/g/nope ] && echo ${A}-notfile", ["ok-notfile"])
run(b"[ 1 -eq 1 ] && [ 2 -ne 3 ] && [ 4 -ge 4 ] && [ 5 -le 5 ] && echo ${A}-ints", ["ok-ints"])
run(b"[ abc = abc ]; echo st=$?", ["st=0"])
run(b"[ -f /tmp/g/nope ]; echo st=$?", ["st=1"])

# ---- döngüler ----
run(b"for i in 1 2 3; do echo n$i; done", ["n1", "n2", "n3"])
run(b"for i in 1 2 3 4; do if [ $i = 3 ]; then break; fi; echo b$i; done", ["b1", "b2"], absent=["b3", "b4"])
run(b"for i in 1 2 3; do if [ $i = 2 ]; then continue; fi; echo c$i; done", ["c1", "c3"], absent=["c2"])
run(b"for i in a b; do for j in x y; do echo $i$j; done; done", ["ax", "ay", "bx", "by"])
run(b"for i in a b; do for j in x y; do if [ $j = y ]; then break 2; fi; echo d$i$j; done; done", ["dax"], absent=["day", "dbx"])
run(b'for x in "a b" c; do echo "[$x]"; done', ["[a b]", "[c]"])
run(b"until [ -f /tmp/g/flag ]; do touch /tmp/g/flag; echo ${A}-made; done", ["ok-made"])
run(b"while false; do echo $N; done", [], absent=["never"])
run(b"rm /tmp/g/flag; until [ -f /tmp/g/flag ]; do touch /tmp/g/flag; done; echo ${A}-after", ["ok-after"])

# ---- çok satırlı giriş (devam istemi) ----
segment = run_lines([b"for i in u v", b"do", b"echo m$i", b"done"], ["mu", "mv", "> "])
segment = run_lines([b"if true; then echo ${A}-cont", b"fi"], ["ok-cont", "> "])
run(b"fi", ["sozdizimi hatasi"])
run_lines([b'echo "ab', b'cd" | wc'], ["2 2 6", "> "])  # acik tirnak devam istemi verir

# ---- betik dosyası, #!, argümanlar ----
run(b"echo '#!/bin/sh' > /tmp/s.sh", [])
for line in [
    b"echo argc=$# first=$1 second=$2",
    b'for a in "$@"; do echo arg=$a; done',
    b'if [ "$1" = x ]; then echo xfirst; fi',
    b"# yorum satiri",
    b"echo zero=$0   # satir sonu yorumu",
    b"exit 7",
    b"echo not-reached",
]:
    run(b"echo '" + line + b"' >> /tmp/s.sh", [])
run(b"sh /tmp/s.sh x y", ["argc=2 first=x second=y", "arg=x", "arg=y", "xfirst", "zero=/tmp/s.sh", "[cikis kodu 7]"], absent=["not-reached"])
run(b"/tmp/s.sh p q", ["argc=2 first=p second=q", "arg=p", "arg=q", "zero=/tmp/s.sh", "[cikis kodu 7]"], absent=["xfirst", "not-reached"])
run(b"sh -c 'echo c0=$0 c1=$1' nm ar", ["c0=nm c1=ar"])
run(b"sh -c 'shift; echo s=$1 n=$#' nm a b c", ["s=b n=2"])
run(b"echo line1 | sh -c 'read V; echo got=$V'", ["got=line1"])
run(b"sh -c 'exit 3'; echo st=$?", ["st=3"])
run(b"sh /tmp/yok.sh", ["acilamadi"])

# ---- eski davranış bozulmadı ----
run(b"echo \"a b\" > /tmp/q.txt; cat /tmp/q.txt | wc", ["1 2 4"])
run(b"ls /bin | grep fs | wc", ["1 1 7"])
run(b"echo bir | cat | cat | wc", ["1 1 4"])
run(b"echo ${A}-final", ["ok-final"])

sys.exit(shell.finish())
