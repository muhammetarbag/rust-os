"""OS'u ./run.sh ile QEMU'da başlatıp kabuğu seri porttan süren küçük test altyapısı."""
import atexit
import os
import re
import select
import subprocess
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
ANSI = re.compile(rb"\x1b\[[0-9;=?]*[A-Za-z]")
PROMPT = rb"sh:/[^\n$]*\$ "


class Shell:
    def __init__(self, boot_timeout=300, fresh_disk=False, env=None):
        self.failures = 0
        if fresh_disk:
            # Her testte aynı başlangıç: ext2 imajını sil, run.sh yeniden oluşturur
            disk = os.path.join(ROOT, "target", "disk.img")
            if os.path.exists(disk):
                os.remove(disk)
        self.buffer = b""
        self.proc = subprocess.Popen(
            ["./run.sh"], cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=dict(os.environ, **(env or {}))
        )
        # Test istisnayla biterse QEMU arkada kalmasın (disk kilidini tutup sonraki testleri kilitlerdi)
        atexit.register(lambda: self.proc.poll() is None and self.proc.kill())
        print("QEMU basliyor (derleme + acilis testleri bir iki dakika surebilir)...", flush=True)
        self.wait_for(rb"RustOS kabugu", boot_timeout)
        self.wait_for(rb"sh:/\$ ", 10)

    def clean(self):
        return ANSI.sub(b"", self.buffer).replace(b"\r", b"")

    def _pump(self, timeout):
        ready, _, _ = select.select([self.proc.stdout], [], [], timeout)
        if ready:
            chunk = os.read(self.proc.stdout.fileno(), 65536)
            if chunk:
                self.buffer += chunk

    def wait_for(self, pattern, timeout, start=0):
        deadline = time.time() + timeout
        while time.time() < deadline:
            match = re.compile(pattern).search(self.clean(), start)
            if match:
                return match
            self._pump(0.2)
        print("ZAMAN ASIMI, bekleniyordu:", pattern)
        print(self.clean().decode(errors="replace")[-3000:])
        self.proc.kill()
        sys.exit(2)

    def run(self, command, expected, absent=(), timeout=30):
        """Komutu gönderir, sonraki istem gelene kadar çıktıyı toplar, beklenen parçaları arar."""
        before = len(self.clean())
        self.proc.stdin.write(command + b"\n")
        self.proc.stdin.flush()
        match = self.wait_for(PROMPT, timeout, before + len(command))
        segment = self.clean()[before : match.end()].decode(errors="replace")
        ok = all(text in segment for text in expected) and not any(text in segment for text in absent)
        print(("[ok]   " if ok else "[HATA] ") + repr(command.decode(errors="replace")), flush=True)
        if not ok:
            self.failures += 1
            print("       beklenen:", expected, "yasak:", list(absent))
            print("       alinan  :", repr(segment))
        return segment

    def finish(self):
        """`exit` gönderir; QEMU'nun kapanmasını ve çıkış kodunu denetler."""
        self.proc.stdin.write(b"exit\n")
        self.proc.stdin.flush()
        try:
            status = self.proc.wait(timeout=30)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            print("[HATA] exit sonrasi QEMU kapanmadi")
            sys.exit(1)
        self.buffer += self.proc.stdout.read()
        good = b"sistem kapatiliyor" in self.clean() and status == 1
        print(("[ok]   " if good else "[HATA] ") + f"exit sonrasi sistem kapandi (QEMU cikis kodu {status}, beklenen 1)")
        if not good:
            self.failures += 1
        print("\nSONUC:", "hepsi gecti" if self.failures == 0 else f"{self.failures} test basarisiz")
        return 1 if self.failures else 0
