#!/usr/bin/env python3
"""Kesme tabanlı ağ G/Ç testi (F maddesi): virtio-net alım kesmesi ağ iş parçacığını anında uyandırır. Aynı `ping` iki
kipte ölçülür (mikrosaniye hassasiyetli TSC saatiyle): kesme açıkken ve kapalıyken (10 ms'de bir yoklama). Kesme açıkken
ortalama gidiş-dönüş süresi belirgin biçimde kısa olmalı; kapalıyken kesme sayacı artmamalı.
Kullanım: python3 -I tests/irq_test.py"""
import re
import sys

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Shell  # noqa: E402

failures = 0


def check(name, ok, detail=""):
    global failures
    print(("[ok]   " if ok else "[HATA] ") + name + (f"  {detail}" if detail and not ok else ""), flush=True)
    failures += 0 if ok else 1


shell = Shell()


def interrupts():
    segment = shell.run(b"ifconfig", [])
    match = re.search(r"kesme: IRQ (\d+) \((\d+) alim kesmesi\)", segment)
    return (int(match.group(1)), int(match.group(2))) if match else None


def average_rtt_ms(count=10):
    segment = shell.run(f"ping 10.0.2.2 {count}".encode(), [f"{count} gonderildi, {count} yanit alindi"], timeout=120)
    values = [float(m) for m in re.findall(r"sure=(\d+\.\d+) ms", segment)]
    return sum(values) / len(values) if values else None, values


info = interrupts()
check("ag karti bir IRQ hattina bagli (ifconfig: kesme: IRQ N)", info is not None, "ifconfig'te 'kesme: yok' ya da satir yok")

shell.run(b"netirq on", ["netirq: IRQ"])
before = interrupts()
average_on, values_on = average_rtt_ms()
after = interrupts()
print(f"       kesme acik : ortalama {average_on} ms, ornekler {values_on}", flush=True)
check("kesme acikken alim kesmeleri geldi", before and after and after[1] > before[1], f"{before} -> {after}")

shell.run(b"netirq off", ["netirq: IRQ"])
before_off = interrupts()
average_off, values_off = average_rtt_ms()
after_off = interrupts()
print(f"       kesme kapali: ortalama {average_off} ms, ornekler {values_off}", flush=True)
check("kesme kapaliyken sayac artmadi (hat maskeli)", before_off and after_off and after_off[1] - before_off[1] <= 1, f"{before_off} -> {after_off}")

check("kesme acikken ortalama RTT < 3 ms", average_on is not None and average_on < 3.0, f"{average_on}")
check("kesme acik RTT, yoklamadan en az 2 kat kisa", average_on is not None and average_off is not None and average_on * 2 < average_off, f"acik {average_on} kapali {average_off}")

shell.run(b"netirq on", ["netirq: IRQ"])
shell.run(b"ping 10.0.2.2 2", ["2 gonderildi, 2 yanit alindi"], timeout=60)  # yeniden açıldıktan sonra da çalışıyor

shell.failures += failures
sys.exit(shell.finish())
