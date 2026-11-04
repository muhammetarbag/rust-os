#!/usr/bin/env python3
"""SMP başlangıcı testi (F maddesi, kapsam: yalnızca ikinci çekirdeğin çalıştığını göstermek): QEMU `-smp 2` ile açılır;
açılış günlüğünde ek çekirdek bildirilir, `cpuinfo` nabız sayacının arttığını gösterir (ek çekirdek gerçekten kod
çalıştırıyor) ve sistem (kabuk, ağ) bununla sağlıklı çalışır. Kullanım: python3 -I tests/smp_test.py"""
import re
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Shell  # noqa: E402

failures = 0


def check(name, ok, detail=""):
    global failures
    print(("[ok]   " if ok else "[HATA] ") + name + (f"  {detail}" if detail and not ok else ""), flush=True)
    failures += 0 if ok else 1


shell = Shell(env={"QEMU_EXTRA": "-smp 2"})
boot = shell.clean().decode(errors="replace")
check("acilis gunlugunde ek cekirdek calisiyor", "smp: 2 cekirdek (BSP + 1 ek cekirdek calisiyor)" in boot, next((line for line in boot.splitlines() if "smp" in line), "smp satiri yok"))


def heartbeat():
    segment = shell.run(b"cpuinfo", ["cekirdek=2 calisan_ap=1"])
    match = re.search(r"nabiz=(\d+)", segment)
    return int(match.group(1)) if match else -1


first = heartbeat()
end = __import__("time").time() + 0.5
while __import__("time").time() < end:
    shell._pump(0.1)
second = heartbeat()
check("ek cekirdek calisiyor: nabiz sayaci artti", first > 0 and second > first + 1000, f"{first} -> {second}")
shell.run(b"echo kabuk-saglam", ["kabuk-saglam"])
shell.run(b"ping 10.0.2.2 2", ["2 gonderildi, 2 yanit alindi"], timeout=60)  # ek cekirdekle ag de saglam

shell.failures += failures
sys.exit(shell.finish())
