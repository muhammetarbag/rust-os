"""Tüm testleri sırayla çalıştırır ve özet basar. Kullanım: python3 -I tests/run_all.py [test_adı ...]

Testler tek QEMU/disk paylaştığı için paralel koşturulamaz (disk_test ve tools_test diski sıfırlar).
Her testin çıktısı LOG_DIR (varsayılan /tmp/rustos-tests) altında <ad>.log olarak saklanır.
Çıkış kodu: hepsi geçtiyse 0, değilse düşen test sayısı.
"""
import os
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
LOG_DIR = os.environ.get("LOG_DIR", "/tmp/rustos-tests")
ALL = [
    "shell_test", "script_test", "tcc_test", "disk_test", "signal_test", "jobs_test", "net_test", "tcp_test", "loopback_test", "poll_test", "ipc_proc_test", "pthread_test", "dhcp_test", "dhcp_renew_test",
    "sigh_test", "jobctl_test", "tools_test", "cache_test", "stack_test", "mmap_test", "kstack_test", "irq_test", "smp_test", "tty_test", "busybox_test", "diskirq_test", "writeback_test",
]


def main():
    names = sys.argv[1:] or ALL
    if not sys.argv[1:] and not os.path.exists(os.path.join(HERE, "..", "third_party", "busybox", "busybox")):
        print("busybox kurulu degil (./tools/build-busybox.sh): busybox_test atlandi")
        names = [name for name in names if name != "busybox_test"]
    os.makedirs(LOG_DIR, exist_ok=True)
    results = []
    for name in names:
        started = time.time()
        with open(os.path.join(LOG_DIR, name + ".log"), "wb") as log:
            code = subprocess.call([sys.executable, "-I", os.path.join(HERE, name + ".py")], stdout=log, stderr=subprocess.STDOUT)
        results.append((name, code, time.time() - started))
        print(f"{'gecti' if code == 0 else 'DUSTU'}  {name:<14} {results[-1][2]:6.0f} sn  (cikis {code})", flush=True)
    failed = [name for name, code, _ in results if code != 0]
    print(f"\n{len(results) - len(failed)}/{len(results)} test gecti" + (f"; dusenler: {', '.join(failed)}; kayitlar: {LOG_DIR}" if failed else ""))
    return len(failed)


if __name__ == "__main__":
    sys.exit(main())
