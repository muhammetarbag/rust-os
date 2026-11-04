#!/usr/bin/env python3
"""Dosya araçları ve düzenleyici testi (D maddesi): rename/ftruncate/utimensat çağrıları, `cp mv head tail sort uniq tee
touch truncate date ls -l more`, ext2 üzerinde rename/kısaltma (ardından ana makinede e2fsck) ve OS içinde `ed` ile C
dosyası yazıp `tcc` ile derleme. Kullanım: python3 -I tests/tools_test.py (musl ve tcc kurulu olmalı; diski sıfırlar)"""
import os
import re
import subprocess
import sys
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import PROMPT, ROOT, Shell  # noqa: E402

DISK = os.path.join(ROOT, "target", "disk.img")
failures = 0


def check(name, ok, detail=""):
    global failures
    print(("[ok]   " if ok else "[HATA] ") + name + (f"  {detail}" if detail and not ok else ""), flush=True)
    failures += 0 if ok else 1


def wc_lines(command):
    """`... | wc` çıktısındaki satır sayısı (ilk sayı)."""
    segment = run(command)
    match = re.search(r"^(\d+) \d+ \d+$", segment.replace("\r", ""), re.M)
    return int(match.group(1)) if match else -1


def lines_of(segment):
    """Çıktıyı satırlara böler; ilk satır (komutun yankısı) ve istem atılır."""
    parts = segment.replace("\r", "").split("\n")
    return [part for part in parts[1:] if not part.startswith("sh:")]


shell = Shell(fresh_disk=True)


def run(command, expected=(), absent=(), timeout=60):
    return shell.run(command.encode(), list(expected), absent=list(absent), timeout=timeout)


# ---- gerçek saat (RTC) ----
segment = run("date", ["UTC (unix "])
guest_unix = int(re.search(r"unix (\d+)", segment).group(1))
check("date: RTC saati ana makine saatiyle uyumlu (+-120 sn)", abs(guest_unix - time.time()) < 120, f"guest {guest_unix} ana makine {int(time.time())}")

# ---- sort / uniq / head / tail / tee (RAM /tmp) ----
for text in ["elma", "armut", "elma", "kiraz", "armut", "armut"]:
    run(f"echo {text} >> /tmp/f.txt")
segment = run("sort /tmp/f.txt")
check("sort", lines_of(segment) == ["armut", "armut", "armut", "elma", "elma", "kiraz"], repr(segment))
segment = run("sort -r /tmp/f.txt")
check("sort -r", lines_of(segment) == ["kiraz", "elma", "elma", "armut", "armut", "armut"], repr(segment))
segment = run("sort -u /tmp/f.txt")
check("sort -u", lines_of(segment) == ["armut", "elma", "kiraz"], repr(segment))
segment = run("sort /tmp/f.txt | uniq -c")
check("sort | uniq -c", lines_of(segment) == ["      3 armut", "      2 elma", "      1 kiraz"], repr(segment))
for number in ["10", "9", "100", "1"]:
    run(f"echo {number} >> /tmp/n.txt")
check("sort (bayt sirasi)", lines_of(run("sort /tmp/n.txt")) == ["1", "10", "100", "9"])
check("sort -n (sayisal)", lines_of(run("sort -n /tmp/n.txt")) == ["1", "9", "10", "100"])
check("sort -rn", lines_of(run("sort -rn /tmp/n.txt")) == ["100", "10", "9", "1"])
segment = run("head -n 2 /tmp/f.txt")
check("head -n 2", lines_of(segment) == ["elma", "armut"], repr(segment))
segment = run("tail -n 3 /tmp/f.txt")
check("tail -n 3", lines_of(segment) == ["armut", "kiraz", "armut", "armut"][1:], repr(segment))
check("head -n 5 | wc", wc_lines("head -n 5 /usr/include/stdio.h | wc") == 5)
check("tail -n 7 | wc", wc_lines("tail -n 7 /usr/include/stdio.h | wc") == 7)
run("echo merhaba | tee /tmp/t1.txt /tmp/t2.txt", ["merhaba"])
run("cat /tmp/t1.txt", ["merhaba"])
run("cat /tmp/t2.txt", ["merhaba"])
run("echo ikinci | tee -a /tmp/t1.txt", ["ikinci"])
segment = run("cat /tmp/t1.txt")
check("tee -a ekledi", lines_of(segment) == ["merhaba", "ikinci"], repr(segment))

# ---- cp / mv ----
run("cp /tmp/f.txt /tmp/g.txt")
check("cp: kopya 6 satir", wc_lines("cat /tmp/g.txt | wc") == 6)
run("mkdir /tmp/d")
run("cp /tmp/f.txt /tmp/d")
run("ls /tmp/d", ["f.txt"])
run("cp /tmp/yok /tmp/z", ["cp:"])
run("mv /tmp/g.txt /tmp/h.txt")
segment = run("ls /tmp")
check("mv: eski ad gitti, yeni ad geldi", "h.txt" in segment and "g.txt" not in segment.replace("mv /tmp/g.txt", ""), repr(segment))
check("mv: icerik korundu (6 satir)", wc_lines("cat /tmp/h.txt | wc") == 6)
run("mv /tmp/h.txt /tmp/d")
run("ls /tmp/d", ["f.txt", "h.txt"])
run("mv /tmp/t2.txt /tmp/t1.txt")  # var olan dosyanin ustune
segment = run("cat /tmp/t1.txt")
check("mv: hedef dosya degistirildi", lines_of(segment) == ["merhaba"], repr(segment))
run("mv /tmp/d /tmp/e")
run("ls /tmp/e", ["f.txt", "h.txt"])
run("mv /tmp/e /tmp/e/x", ["mv:", "-22"])  # dizini kendi altina tasima
run("mv /tmp/f.txt /data/f.txt")  # dosya sistemleri arasi: kopyala + sil
check("mv: farkli dosya sistemine kopyalandi (6 satir)", wc_lines("cat /data/f.txt | wc") == 6)
check("mv: farkli dosya sisteminde kaynak silindi", "f.txt" not in run("ls /tmp"))
run("mv /bin/echo /tmp/e", ["mv:"])  # salt okunur kaynak

# ---- touch / truncate / ls -l ----
run("touch /tmp/yeni.txt")
segment = run("ls -l /tmp")
today = time.strftime("%Y-%m-%d", time.gmtime())
yesterday = time.strftime("%Y-%m-%d", time.gmtime(time.time() - 86400))
tomorrow = time.strftime("%Y-%m-%d", time.gmtime(time.time() + 86400))
row = next((line for line in lines_of(segment) if line.endswith(" yeni.txt")), "")
check("touch + ls -l: bos dosya, bugunun tarihi", bool(re.match(r"-rwx\S+\s+0 (\d{4}-\d\d-\d\d) \d\d:\d\d yeni.txt", row)) and any(day in row for day in (yesterday, today, tomorrow)), repr(row))
run("truncate -s 5000 /tmp/buyuk")
row = next((line for line in lines_of(run("ls -l /tmp")) if line.endswith(" buyuk")), "")
check("truncate -s 5000 (RAM)", re.search(r"\s5000 \d{4}", row) is not None, repr(row))
run("truncate -s 10 /tmp/buyuk")
row = next((line for line in lines_of(run("ls -l /tmp")) if line.endswith(" buyuk")), "")
check("truncate -s 10 (kisaltma)", re.search(r"\s10 \d{4}", row) is not None, repr(row))
run("truncate -s 2K /tmp/buyuk")
run("sum /tmp/buyuk", ["bayt=2048 toplam=0"])  # uzatilan bolum sifir
run("touch /data/zaman.txt")
row = next((line for line in lines_of(run("ls -l /data")) if line.endswith(" zaman.txt")), "")
check("touch + ls -l (ext2)", any(day in row for day in (yesterday, today, tomorrow)), repr(row))
run("ls -l /tmp/e", ["f.txt"])  # dizin listesi

# ---- ext2: rename, kisaltma, uzatma (sonra ana makinede e2fsck) ----
run("mkdir /data/proje")
run("echo a > /data/proje/a.txt")
run("mv /data/proje/a.txt /data/proje/b.txt")
run("mkdir /data/diger")
run("mv /data/proje/b.txt /data/diger/c.txt")  # dizinler arasi
run("mv /data/diger /data/proje/diger2")  # dizin baska ebeveyne (.. ve baglanti sayilari)
run("ls /data/proje", ["diger2"])
run("ls /data/proje/diger2", ["c.txt"])
run("cat /data/proje/diger2/c.txt", ["a"])
run("echo birinci > /data/x1")
run("echo ikinci > /data/x2")
run("mv /data/x1 /data/x2")  # var olanin ustune
segment = run("cat /data/x2")
check("ext2 mv: hedef degistirildi", lines_of(segment) == ["birinci"], repr(segment))
run("ls /data", absent=["x1"])
run("cp /bin/tcc /data/tcc.copy", timeout=120)
run("truncate -s 1000 /data/tcc.copy")  # cok sayida blok serbest
row = next((line for line in lines_of(run("ls -l /data")) if line.endswith(" tcc.copy")), "")
check("ext2 truncate -s 1000", re.search(r"\s1000 \d{4}", row) is not None, repr(row))
run("truncate -s 300000 /data/tcc.copy")  # uzatma: bosluk (sifir)
row = next((line for line in lines_of(run("ls -l /data")) if line.endswith(" tcc.copy")), "")
check("ext2 truncate -s 300000", re.search(r"\s300000 \d{4}", row) is not None, repr(row))
run("echo ABCDEFGHIJ > /data/z")
run("truncate -s 4 /data/z")
run("truncate -s 11 /data/z")
run("sum /data/z", ["bayt=11 toplam=266"])  # ABCD = 65+66+67+68; kisaltilan kisim sifirlanmis, eski veri geri gelmedi
run("mv /data/x2 /data/x2")  # ayni ad: etkisiz
run("rm /data/z")

# ---- ed ile C dosyasi yaz, tcc ile derle, calistir ----
def ed_session(path, script, timeout=60):
    before = len(shell.clean())
    shell.proc.stdin.write(f"ed {path}\n".encode() + "".join(line + "\n" for line in script).encode())
    shell.proc.stdin.flush()
    match = shell.wait_for(PROMPT, timeout, before)
    return shell.clean()[before : match.end()].decode(errors="replace").replace("\r", "")


source = ["#include <stdio.h>", "int main(void) {", 'printf("merhaba ed %d\\n", 6 * 7);', "return 0;", "}"]
size = sum(len(line) + 1 for line in source)
output = ed_session("/tmp/ed1.c", ["a", *source, ".", "w", "q"])
check("ed: yeni dosya, ekleme kipi, w bayt sayisini yazdi", "/tmp/ed1.c: yeni dosya" in output and f"\n{size}\n" in output, repr(output))
check("ed: dosya 5 satir", wc_lines("cat /tmp/ed1.c | wc") == 5)
run("tcc -static -o /tmp/ed1 /tmp/ed1.c", absent=["error", "ENOSYS"], timeout=180)
run("/tmp/ed1", ["merhaba ed 42"])

output = ed_session(
    "/tmp/ed1.c",
    [",n", "3s/6 * 7/10 * 10/", "3p", "2i", "/* ed ile eklendi */", ".", "$=", "w", "q"],
)
check("ed: ,n tum satirlari numaralar", "3\tprintf(" in output and "5\t}" in output, repr(output))
check("ed: s/eski/yeni/ ve p", 'printf("merhaba ed %d\\n", 10 * 10);' in output, repr(output))
check("ed: $= son satir numarasi (i ile 6 oldu)", "\n6\n" in output, repr(output))
run("tcc -static -o /tmp/ed1 /tmp/ed1.c", absent=["error", "ENOSYS"], timeout=180)
run("/tmp/ed1", ["merhaba ed 100"])
run("cat /tmp/ed1.c", ["/* ed ile eklendi */"])

output = ed_session("/tmp/ed1.c", ["99p", "d", "q", "q"])  # gecersiz adres; degisiklik varken ilk q uyarir, ikincisi cikar
check("ed: gecersiz adres ve kaydedilmemis degisiklik uyarisi", "? gecersiz adres" in output and "kaydedilmemis degisiklik var" in output, repr(output))
output = ed_session("/tmp/ed1.c", ["1d", "Q"])  # Q zorla cikar, dosya degismedi
check("ed: Q ile cikinca dosya degismedi (6 satir)", wc_lines("cat /tmp/ed1.c | wc") == 6)
output = ed_session("/tmp/ed1.c", ["2,3c", "int main(void) {", "puts(\"degisti\");", ".", "w", "q"])
run("tcc -static -o /tmp/ed1 /tmp/ed1.c", absent=["error", "ENOSYS"], timeout=180)
run("/tmp/ed1", ["degisti"])

# more (dosya): 25 satirlik dosyada 20. satirdan sonra duraklar, q ile cikar
for number in range(1, 26):
    run(f"echo satir{number} >> /tmp/uzun.txt")
before = len(shell.clean())
shell.proc.stdin.write(b"more /tmp/uzun.txt\n")
shell.proc.stdin.flush()
shell.wait_for(rb"--More--", 20, before)
text = shell.clean()[before:].decode(errors="replace")
check("more: ilk sayfa 20 satir, sonra durur", "satir20" in text and "satir21" not in text, repr(text[-200:]))
shell.proc.stdin.write(b"\n")
shell.proc.stdin.flush()
match = shell.wait_for(PROMPT, 20, before)
text = shell.clean()[before : match.end()].decode(errors="replace")
check("more: Enter ile devam, son satirlar geldi", "satir25" in text, repr(text[-200:]))

code = shell.finish()

# ---- ana makinede ext2 butunlugu ----
result = subprocess.run(["e2fsck", "-fn", DISK], capture_output=True, text=True)
check("e2fsck temiz (rename/kisaltma/uzatma sonrasi)", result.returncode == 0, result.stdout + result.stderr)


def debugfs(command):
    return subprocess.run(["debugfs", "-R", command, DISK], capture_output=True).stdout


check("debugfs: /proje/diger2/c.txt tasindi", debugfs("cat /proje/diger2/c.txt") == b"a\n")
check("debugfs: /x2 icerigi x1'den geldi", debugfs("cat /x2") == b"birinci\n")
check("debugfs: /x1 yok", b"x1" not in debugfs("ls -l /"))
with open(os.path.join(ROOT, "target", "rootfs", "bin", "tcc"), "rb") as handle:
    original = handle.read()
copy = debugfs("cat /tcc.copy")
check("debugfs: /tcc.copy 300000 bayt, ilk 1000 bayt asil, kalan sifir", len(copy) == 300000 and copy[:1000] == original[:1000] and not any(copy[1000:]), f"{len(copy)} bayt")
check("debugfs: /zaman.txt (touch) var", b"zaman.txt" in debugfs("ls -l /"))

sys.exit(1 if failures or code else 0)
