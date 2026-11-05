#!/usr/bin/env python3
"""Loopback testi (ana makine gerekmez): 127.0.0.0/8 ve kendi adresimiz (10.0.2.15) ağa çıkmadan yerel kuyruktan döner.
  ping 127.0.0.1, UDP (udpecho + udpsend), TCP (httpd + wget ile tcc ikilisi, bayt toplamı karşılaştırması), nc ile yankı,
  kapalı porta bağlanma (ECONNREFUSED), kendi ağ adresine bağlanma, paket kaybında (netdrop) yeniden gönderim
Kullanım: python3 -I tests/loopback_test.py"""
import os
import re
import sys
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Shell  # noqa: E402

shell = Shell()
run = shell.run
sync_count = 0


def sync():
    """Arka plan işleri fazladan istem basar; `echo sync-N` ile hepsi tüketilir, sonraki `run` doğru istemi bekler."""
    global sync_count
    sync_count += 1
    shell.proc.stdin.write(f"echo sync-{sync_count}\n".encode())
    shell.proc.stdin.flush()
    shell.wait_for(rf"sync-{sync_count}\n(sh:/[^\n$]*\$ )".encode(), 20)

def stats():
    """tcpstats: (yeniden gonderim, hizli, zaman asimi, en buyuk cwnd, son ssthresh)"""
    segment = run(b"tcpstats", ["yeniden_gonderim="])
    found = re.search(r"yeniden_gonderim=(\d+) hizli=(\d+) zaman_asimi=(\d+) en_buyuk_cwnd=(\d+) son_ssthresh=(\d+)", segment)
    return tuple(int(v) for v in found.groups()) if found else None


def check(name, ok, detail=""):
    print(("[ok]   " if ok else "[HATA] ") + name, flush=True)
    if not ok:
        shell.failures += 1
        if detail:
            print("       " + detail)


# ---- ICMP ----
run(b"ping 127.0.0.1 3", ["3 gonderildi, 3 yanit alindi"], absent=["zaman asimi"], timeout=60)

# ---- UDP ----
shell.proc.stdin.write(b"udpecho 7777 &\n")
shell.proc.stdin.flush()
shell.wait_for(rb"udpecho: 7777 numarali portu dinliyorum", 20)
time.sleep(0.3)
sync()
run(b"udpsend 127.0.0.1 7777 selam-loopback", ["selam-loopback"], timeout=60)

# ---- TCP: httpd + wget ----
shell.proc.stdin.write(b"httpd 8080 &\n")
shell.proc.stdin.flush()
shell.wait_for(rb"httpd: 8080 numarali portu dinliyorum", 20)
time.sleep(0.3)
sync()
original = run(b"sum /bin/tcc", ["bayt="])
expected = re.search(r"bayt=(\d+) toplam=(\d+)", original)
before = stats()
started = time.time()
run(b"wget http://127.0.0.1:8080/bin/tcc /tmp/tcc.l", ["bayt indirildi"], timeout=120)
elapsed = time.time() - started
after = stats()
check(f"434 KB loopback indirmesi hizli ({elapsed:.1f} sn < 10 sn)", elapsed < 10)
check("kayipsiz aktarimda yeniden gonderim ve zaman asimi yok", after is not None and before is not None and after[:3] == before[:3], f"{before} -> {after}")
check("Reno: yavas baslangic cwnd'yi baslangic degerinin (10 segment = 14600) ustune buyuttu", after is not None and after[3] > 14600, str(after))
copy = run(b"sum /tmp/tcc.l", ["bayt="])
got = re.search(r"bayt=(\d+) toplam=(\d+)", copy)
ok = expected is not None and got is not None and expected.groups() == got.groups() and int(got.group(1)) > 400_000
print(("[ok]   " if ok else "[HATA] ") + f"loopback uzerinden tcc ikilisi birebir ayni ({got.group(1) if got else '?'} bayt)", flush=True)
if not ok:
    shell.failures += 1
    print("       beklenen:", expected and expected.groups(), "alinan:", got and got.groups())

run(b"wget http://10.0.2.15:8080/bin/tcc /tmp/tcc.m", ["bayt indirildi"], timeout=120)  # kendi ag adresimiz de yerel
run(b"sum /tmp/tcc.m", [f"toplam={expected.group(2)}" if expected else "bayt="])
run(b"wget http://127.0.0.1:8080/yok.bin", ["404"])

# ---- nc ile yankı: iki süreç, biri dinler ----
run(b"busybox printf 'GET /yok HTTP/1.0\\r\\n\\r\\n' | nc 127.0.0.1 8080", ["404"], timeout=60)  # nc: stdin + soket, tek surec
run(b"nc 127.0.0.1 9", ["baglanti kurulamadi (-111)"], timeout=60)  # kapalı port -> RST -> ECONNREFUSED

# ---- paket kaybında yeniden gönderim (loopback) ----
before = stats()
run(b"netdrop 20", [])
run(b"wget http://127.0.0.1:8080/bin/tcc /tmp/tcc.n", ["bayt indirildi"], timeout=300)
run(b"netdrop 0", [])
after = stats()
check("kayipli aktarimda yeniden gonderim oldu", after is not None and before is not None and after[0] > before[0], f"{before} -> {after}")
check("kayipta ssthresh dustu (Reno: sinirsiz degil)", after is not None and 0 < after[4] < 1 << 20, str(after))
copy = run(b"sum /tmp/tcc.n", ["bayt="])
got = re.search(r"bayt=(\d+) toplam=(\d+)", copy)
ok = expected is not None and got is not None and expected.groups() == got.groups()
print(("[ok]   " if ok else "[HATA] ") + "kayipli loopback indirmesi birebir ayni", flush=True)
if not ok:
    shell.failures += 1

run(b"echo kabuk-saglam", ["kabuk-saglam"])
if os.environ.get("DUMP"):  # hata ayiklama: tum seri cikti
    with open(os.environ["DUMP"], "w") as dump:
        dump.write(shell.clean().decode(errors="replace"))
sys.exit(shell.finish())
