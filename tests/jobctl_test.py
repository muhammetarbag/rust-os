#!/usr/bin/env python3
"""İş denetimi testi: Ctrl-Z (SIGTSTP), kabukta `bg`/`fg`/`jobs`, SIGSTOP/SIGCONT, durdurulmuş işin gerçekten
çalışmadığı ve devam edince çalıştığı (`ticker` çıktısından). Kullanım: python3 -I tests/jobctl_test.py"""
import re
import sys
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import PROMPT, Shell  # noqa: E402

shell = Shell()
failures = 0


def check(name, ok, detail=""):
    global failures
    print(("[ok]   " if ok else "[HATA] ") + name + (f"  {detail}" if detail and not ok else ""), flush=True)
    failures += 0 if ok else 1


def pump(seconds):
    """Beklerken QEMU çıktısını okur (harness yalnızca wait_for/run içinde okur; `time.sleep` tamponu büyütmez)."""
    end = time.time() + seconds
    while time.time() < end:
        shell._pump(0.1)


def send(data):
    shell.proc.stdin.write(data)
    shell.proc.stdin.flush()


def ticks_since(mark):
    return len(re.findall(r"tik \d+", shell.clean()[mark:].decode(errors="replace")))


def start_foreground(command, wait_text):
    before = len(shell.clean())
    send(command + b"\n")
    shell.wait_for(wait_text, 20, before)
    return before


def stop_with_ctrl_z():
    mark = len(shell.clean())
    send(b"\x1a")
    match = shell.wait_for(PROMPT, 20, mark)
    return shell.clean()[mark : match.end()].decode(errors="replace")


# ---- ticker: Ctrl-Z ile durur, bg ile devam eder, fg + Ctrl-C ile biter ----
start_foreground(b"ticker 200", rb"tik 2")
segment = stop_with_ctrl_z()
check("Ctrl-Z: 'Durduruldu' bildirildi ve istem geldi", "[1] Durduruldu   ticker 200" in segment, repr(segment))
mark = len(shell.clean())
pump(1.5)
check("durdurulmus is calismiyor (1,5 sn'de yeni tik yok)", ticks_since(mark) == 0, f"{ticks_since(mark)} tik")
shell.run(b"jobs", ["[1]", "Durduruldu", "ticker 200"])
segment = shell.run(b"bg", ["[1] ticker 200 &"])
mark = len(shell.clean())
pump(1.5)
check("bg sonrasi is devam etti (1,5 sn'de tik geliyor)", ticks_since(mark) >= 3, f"{ticks_since(mark)} tik")
shell.run(b"jobs", ["[1]", "Calisiyor", "ticker 200"])

# fg: ön plana al, Ctrl-C ile bitir
mark = len(shell.clean())
send(b"fg\n")
pump(1.0)
send(b"\x03")
match = shell.wait_for(PROMPT, 20, mark)
segment = shell.clean()[mark : match.end()].decode(errors="replace")
check("fg + Ctrl-C: is sonlandi (kod 130)", "[cikis kodu 130]" in segment, repr(segment))
shell.run(b"jobs", [], absent=["ticker"])

# ---- CPU'ya bağlı program (sistem çağrısı yapmaz): durdurma kesme yolundan olur ----
start_foreground(b"spin", rb"spin: donuyorum")
pump(0.5)
segment = stop_with_ctrl_z()
check("spin Ctrl-Z ile durduruldu", "Durduruldu   spin" in segment, repr(segment))
shell.run(b"echo kabuk-calisiyor", ["kabuk-calisiyor"])
shell.run(b"bg", ["spin &"])
shell.run(b"jobs", ["Calisiyor", "spin"])
mark = len(shell.clean())
send(b"fg\n")
pump(0.7)
send(b"\x03")
match = shell.wait_for(PROMPT, 20, mark)
segment = shell.clean()[mark : match.end()].decode(errors="replace")
check("spin: bg, fg ve Ctrl-C", "[cikis kodu 130]" in segment, repr(segment))

# ---- boru hattı: tüm aşamalar birlikte durur ve devam eder ----
start_foreground(b"ticker 200 | cat", rb"tik 2")
segment = stop_with_ctrl_z()
check("boru hatti Ctrl-Z ile durduruldu", "Durduruldu   ticker 200 | cat" in segment, repr(segment))
mark = len(shell.clean())
pump(1.2)
check("durdurulmus boru hatti calismiyor", ticks_since(mark) == 0, f"{ticks_since(mark)} tik")
shell.run(b"bg", ["ticker 200 | cat &"])
mark = len(shell.clean())
pump(1.5)
check("boru hatti bg ile devam etti", ticks_since(mark) >= 3, f"{ticks_since(mark)} tik")
mark = len(shell.clean())
send(b"fg\n")
pump(0.8)
send(b"\x03")
shell.wait_for(PROMPT, 20, mark)

# ---- kill ile SIGSTOP / SIGCONT ----
segment = shell.run(b"ticker 200 &", [])
found = re.search(r"\[(\d+)\] (\d+)", segment)
assert found, f"is numarasi/pid satiri yok: {segment!r}"
pid = found.group(2)
pump(0.8)
shell.run(f"kill -19 {pid}".encode(), [])
pump(0.4)
mark = len(shell.clean())
pump(1.5)
check("SIGSTOP: ticker durdu", ticks_since(mark) == 0, f"{ticks_since(mark)} tik")
shell.run(f"kill -18 {pid}".encode(), [])
mark = len(shell.clean())
pump(1.5)
check("SIGCONT: ticker devam etti", ticks_since(mark) >= 3, f"{ticks_since(mark)} tik")
shell.run(f"kill -9 {pid}".encode(), [])
pump(0.5)
shell.run(b"jobs", [], absent=["Durduruldu"])

# durdurulmuş işe SIGKILL de ulaşır
segment = shell.run(b"ticker 200 &", [])
found = re.search(r"\[(\d+)\] (\d+)", segment)
assert found, f"is numarasi/pid satiri yok: {segment!r}"
pid = found.group(2)
pump(0.5)
shell.run(f"kill -19 {pid}".encode(), [])
pump(0.4)
# Bildirim çocuğun ne zaman öldüğüne göre ya kill komutunun kendi çıktısında ya da sonraki boş satırda çıkar; ikisi de geçerli
killed = shell.run(f"kill -9 {pid}".encode(), [])
pump(0.6)
segment = killed + shell.run(b"", [])
check("durdurulmus is SIGKILL ile sonlandi ve bildirildi (kod 137)", "Bitti (cikis kodu 137)" in segment, repr(segment))

shell.failures += failures
sys.exit(shell.finish())
