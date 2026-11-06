#!/usr/bin/env python3
"""schedule() yarışı testi: görev durumunu değiştirip SCHEDULER kilidini bıraktıktan sonra schedule() çağrılır, rsp ise daha
sonra `switch_context` içinde kaydedilir. Başka CPU bu arada görevi seçer ya da ölü görevi `reap` ederse bayat yığına geçilir
veya serbest belleğe yazılır. `race-probe` özelliğiyle derlenen çekirdek bunu yakalar ve panikler ("yaris" sonucu).
Yarış düzeltilene kadar aralıklı olarak başarısız olur, bu yüzden run_all'da değildir.
Kullanım: python3 -I tests/smp_race_test.py [tur]
Ortam: RACE_SMP (4), RACE_KVM (0/1), RACE_FEATURES ("race-probe"; boş: yoklamasız çekirdek, "race-widen": pencere genişler),
RACE_WORKERS (6), RACE_ROUNDS (500), RACE_TIMEOUT (300 sn)."""
import os
import re
import sys
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import PROMPT, Shell  # noqa: E402

turns = int(sys.argv[1]) if len(sys.argv) > 1 else 5
smp = os.environ.get("RACE_SMP", "4")
kvm = " -enable-kvm" if os.environ.get("RACE_KVM", "0") == "1" else ""
features = os.environ.get("RACE_FEATURES", "race-probe")
workers = os.environ.get("RACE_WORKERS", "6")
rounds = os.environ.get("RACE_ROUNDS", "500")
timeout = int(os.environ.get("RACE_TIMEOUT", "300"))
command = f"schedstress {workers} {rounds}".encode()


class BootPanic(Exception):
    pass


class RaceShell(Shell):
    latest = None

    def __init__(self, boot_timeout=300, fresh_disk=False, env=None):
        RaceShell.latest = self
        self.booting = True
        super().__init__(boot_timeout=boot_timeout, fresh_disk=fresh_disk, env=env)
        self.booting = False

    def _pump(self, timeout):
        super()._pump(timeout)
        if self.booting and b"PANIC:" in self.buffer:
            raise BootPanic()


def drain(target, idle=8, limit=45):
    """Panik çıktısı yavaş gelir ve çekirdekler birbirine karışabilir: seri çıktı `idle` sn susana kadar okur."""
    started = last_change = time.time()
    size = len(target.buffer)
    while time.time() - started < limit and time.time() - last_change < idle:
        target._pump(0.5)
        if len(target.buffer) != size:
            size = len(target.buffer)
            last_change = time.time()


def extract_panic(text):
    panic_idx = text.find("PANIC:")
    if panic_idx == -1:
        return "panik", ""
    panic_text = text[panic_idx:]
    lines = panic_text.splitlines()
    panic_line = lines[0].strip() if len(lines) > 0 else ""
    next_line = lines[1].strip() if len(lines) > 1 else ""
    detail = f"{panic_line} {next_line}".strip()
    res = "yaris" if "race-probe:" in panic_text else "panik"
    return res, detail


try:
    shell = RaceShell(env={"QEMU_EXTRA": f"-smp {smp}{kvm}", "KERNEL_FEATURES": features})
except BootPanic:
    shell = RaceShell.latest
    shell.booting = False
    drain(shell)
    clean_out = shell.clean().decode(errors="replace")
    res, detail = extract_panic(clean_out)
    print(f"acilis sonuc={res} {detail}", flush=True)
    print("--- SERI ---")
    print(shell.clean().decode(errors="replace")[-3000:])
    print(f"[HATA] {res}\nSONUC: 1 test basarisiz")
    if shell.proc.poll() is None:
        shell.proc.kill()
    sys.exit(1)


def stress():
    """Komutu çalıştırır: ("bitti" | "panik" | "takildi" | "hata", süre, ilgili satır)."""
    before = len(shell.clean())
    started = time.time()
    shell.proc.stdin.write(command + b"\n")
    shell.proc.stdin.flush()
    while time.time() - started < timeout:
        shell._pump(0.2)
        out = shell.clean()[before:]
        if b"PANIC:" in out:
            drain(shell)
            out_str = shell.clean()[before:].decode(errors="replace")
            res, detail = extract_panic(out_str)
            return res, time.time() - started, detail
        if re.search(PROMPT, out[len(command):]):
            done = re.search(rb"schedstress bitti hata=(\d+)", out)
            ok = done and done.group(1) == b"0"
            return ("bitti" if ok else "hata"), time.time() - started, done.group().decode() if done else "cikti yok"
    return "takildi", time.time() - started, ""


outcome = "bitti"
for turn in range(1, turns + 1):
    outcome, took, detail = stress()
    print(f"tur={turn} sonuc={outcome} sure={took:.1f}s {detail}", flush=True)
    if outcome != "bitti":
        break

if outcome == "bitti":
    print("[ok]   yaris yakalanmadi")
    sys.exit(shell.finish())

if outcome in ("panik", "yaris", "takildi"):
    print("--- SERI ---")
    print(shell.clean().decode(errors="replace")[-3000:])

print(f"[HATA] {outcome}\nSONUC: 1 test basarisiz")
shell.proc.kill()
sys.exit(1)
