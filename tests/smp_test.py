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
check("acilis gunlugunde lapic hazir", "lapic: hazir" in boot, next((line for line in boot.splitlines() if "lapic:" in line), "lapic satiri yok"))
check("acilis gunlugunde lapic zamanlayici kalibre edildi", "lapic zamanlayici: 10 ms =" in boot, next((line for line in boot.splitlines() if "lapic zamanlayici" in line), "lapic zamanlayici satiri yok"))
check("acilis gunlugunde ek cekirdek calisiyor", "smp: 2 cekirdek (BSP + 1 ek cekirdek calisiyor)" in boot, next((line for line in boot.splitlines() if "smp" in line), "smp satiri yok"))


def cpu_stats():
    segment = shell.run(b"cpuinfo", ["cekirdek=2 calisan_ap=1"])
    m_hb = re.search(r"nabiz=(\d+)", segment)
    m_tk = re.search(r"ap_vurus=(\d+)", segment)
    hb = int(m_hb.group(1)) if m_hb else -1
    tk = int(m_tk.group(1)) if m_tk else -1
    return hb, tk


first_hb, first_tk = cpu_stats()
end = __import__("time").time() + 0.5
while __import__("time").time() < end:
    shell._pump(0.1)
second_hb, second_tk = cpu_stats()
check("ek cekirdek calisiyor: nabiz sayaci artti", first_hb > 0 and second_hb > first_hb + 50, f"{first_hb} -> {second_hb}")
check("ek cekirdek lapic zamanlayici vuruslari artiyor", first_tk > 0 and second_tk > first_tk, f"{first_tk} -> {second_tk}")
shell.run(b"echo kabuk-saglam", ["kabuk-saglam"])
shell.run(b"ping 10.0.2.2 2", ["2 gonderildi, 2 yanit alindi"], timeout=60)  # ek cekirdekle ag de saglam

# H6b: Kullanıcı alanı paralel görev çalıştırma testi (iki çekirdekte eşzamanlı spinwork)
segment = shell.run(b"spinwork 10000000 & spinwork 12000000", ["bitti"], timeout=30)
segment += shell.run(b"", [])
check("iki spinwork sureci basariyla bitti", segment.count("bitti") >= 2, f"bitti_count={segment.count('bitti')}")
has_cpu0 = "cpu=0" in segment
has_cpu1 = "cpu=1" in segment
check("kullanici gorevleri her iki CPU'da da calisti (SMP paralel ilerleme)", has_cpu0 and has_cpu1, f"cpu0={has_cpu0} cpu1={has_cpu1}")

shell.failures += failures
sys.exit(shell.finish())
