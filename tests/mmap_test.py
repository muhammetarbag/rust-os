#!/usr/bin/env python3
"""VMA, mprotect/COW ve dosya destekli MAP_PRIVATE demand paging testi."""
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


def free_frames():
    segment = shell.run(b"free", ["bos_cerceve="])
    match = re.search(r"bos_cerceve=(\d+)", segment)
    if match is None:
        raise RuntimeError("bos cerceve sayisi ciktiya yazilmadi")
    return int(match.group(1))


# ext2 ilk erişimde önbellek ayırabilir; önce bir ısıtma koşusu yapıp eşlemelerin sızıntısını ölç.
shell.run(b"c-mmapdemo file_ext2", ["file-ext2: izolasyon=1", "sifir_dolgu=1"])
baseline = free_frames()
shell.run(b"c-mmapdemo cow_prot_read", ["cow-prot-read: SIGSEGV alindi ebeveyn=42"])
shell.run(b"c-mmapdemo cow_prot_rw", ["cow-prot-rw: cocuk=99 ebeveyn=42"])
shell.run(b"c-mmapdemo mprotect_nonvma", ["mprotect-nonvma: SIGSEGV alindi ebeveyn=42"])
shell.run(b"c-mmapdemo prot_none", ["prot-none: okuma+yazma SIGSEGV ok"])
shell.run(b"c-mmapdemo munmap_reuse", ["munmap-reuse: ayni_adres=1"])
shell.run(b"c-mmapdemo file_tarfs", ["file-tarfs: ok=1"])
shell.run(b"c-mmapdemo file_ramfs", ["file-ramfs: izolasyon=1", "fork_izolasyon=1", "syscall_oku=1", "sifir_dolgu=1"])
shell.run(b"c-mmapdemo file_ext2", ["file-ext2: izolasyon=1", "fork_izolasyon=1", "syscall_oku=1", "sifir_dolgu=1"])
shell.run(
    b"c-mmapdemo errors",
    ["errors: len=1 fixed=1 munmap=1 mprotect=1/-1/22 offset=1 directory=1 enomem=1 ebadf=1 eacces=1"],
)
after = free_frames()
check("mmap/mprotect/fork testleri sonrasi cerceve sizintisi yok", after == baseline, f"{baseline} -> {after}")

shell.failures += failures
sys.exit(shell.finish())
