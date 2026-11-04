import os, select, shutil, socket, subprocess, sys, threading, time

# Kullanim: ./run.sh ile bir kez derleyin, sonra: python3 tools/boot-hunt.py [ISCI] [ACILIS] [TAKILMA_SN] ["QEMU ek argumanlari"]
# Cok sayida paralel acilis yapar; "RustOS kabugu" gelmezse QEMU monitorunden dokum alip HUNT_TMP'ye yazar.
WT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TMP = os.environ.get("HUNT_TMP", "/tmp/rustos-hunt")
os.makedirs(TMP, exist_ok=True)
WORKERS = int(sys.argv[1]) if len(sys.argv) > 1 else 6
MAX_BOOTS = int(sys.argv[2]) if len(sys.argv) > 2 else 400
HANG_SECS = int(sys.argv[3]) if len(sys.argv) > 3 else 90
EXTRA = sys.argv[4] if len(sys.argv) > 4 else ""
lock = threading.Lock()
stop = threading.Event()
stats = {"boots": 0, "hangs": 0, "times": []}


def setup(w):
    d = f"{TMP}/w{w}"
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    shutil.copytree(f"{WT}/target/esp", f"{d}/esp")
    shutil.copy(f"{WT}/target/disk.img", f"{d}/disk.img")
    shutil.copy(f"{WT}/target/OVMF_VARS.fd", f"{d}/vars.fd")
    return d


def qemu_cmd(d, sock):
    return (["qemu-system-x86_64", "-machine", "q35", "-m", "256M", "-display", "none", "-serial", "stdio", "-no-reboot",
             "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
             "-drive", "if=pflash,format=raw,readonly=on,file=/usr/share/edk2/x64/OVMF_CODE.4m.fd",
             "-drive", f"if=pflash,format=raw,file={d}/vars.fd",
             "-drive", f"format=raw,file=fat:rw:{d}/esp",
             "-drive", f"if=none,id=disk0,format=raw,file={d}/disk.img",
             "-device", "virtio-blk-pci,drive=disk0,disable-modern=on",
             "-netdev", "user,id=net0", "-device", "virtio-net-pci,netdev=net0,disable-modern=on",
             "-monitor", f"unix:{sock},server,nowait"] + EXTRA.split())


def worker(w):
    d = setup(w)
    sock = f"{d}/mon.sock"
    n = 0
    while not stop.is_set():
        with lock:
            if stats["boots"] >= MAX_BOOTS:
                return
            stats["boots"] += 1
            idx = stats["boots"]
        n += 1
        if os.path.exists(sock):
            os.remove(sock)
        proc = subprocess.Popen(qemu_cmd(d, sock), stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        buf = b""
        t0 = time.time()
        booted = False
        while time.time() - t0 < HANG_SECS and not stop.is_set():
            r, _, _ = select.select([proc.stdout], [], [], 0.5)
            if r:
                chunk = os.read(proc.stdout.fileno(), 65536)
                if not chunk:
                    break
                buf += chunk
            if b"RustOS kabugu" in buf:
                booted = True
                break
        dt = time.time() - t0
        if booted:
            with lock:
                stats["times"].append(dt)
            try:
                proc.stdin.write(b"exit\n"); proc.stdin.flush()
                proc.wait(timeout=15)
            except Exception:
                proc.kill()
            proc.wait()
            continue
        if stop.is_set():
            proc.kill(); return
        with lock:
            stats["hangs"] += 1
        out = [f"=== worker {w} boot #{idx} (kendi sayaci {n}) TAKILDI, {dt:.0f} sn ===",
               "--- son cikti ---", buf.decode(errors="replace")[-1500:]]
        try:
            c = socket.socket(socket.AF_UNIX)
            c.connect(sock)
            c.settimeout(5)
            c.recv(4096)
            for cmd in ["info registers", "info pic", "info mtree -f" if False else "info cpus", "x/16i $rip - 32", "info lapic", "info irq"]:
                c.sendall((cmd + "\n").encode())
                time.sleep(0.8)
                out.append(f"--- {cmd} ---\n" + c.recv(65536).decode(errors="replace")[:2500])
            # ikinci ornek: donmus mu ilerliyor mu
            time.sleep(2)
            c.sendall(b"info registers\n"); time.sleep(0.8)
            out.append("--- info registers (2 sn sonra) ---\n" + c.recv(65536).decode(errors="replace")[:2500])
        except Exception as e:
            out.append(f"monitor hatasi: {e}")
        text = "\n".join(out)
        with open(f"{TMP}/hang-w{w}-{idx}.log", "w") as f:
            f.write(text)
        print(text[:400], flush=True)
        print(f"!!! TAKILMA kaydedildi: {TMP}/hang-w{w}-{idx}.log", flush=True)
        # diski de sakla (ikinci acilis semptomu: kalici disk durumu)
        shutil.copy(f"{d}/disk.img", f"{TMP}/hang-disk-w{w}-{idx}.img")
        proc.kill(); proc.wait()
        stop.set()
        return


def reporter():
    while not stop.is_set():
        time.sleep(60)
        with lock:
            t = stats["times"]
            avg = sum(t) / len(t) if t else 0
            mx = max(t) if t else 0
            print(f"[{time.strftime('%H:%M:%S')}] basarili={len(t)} takilma={stats['hangs']} ort={avg:.1f}s maks={mx:.1f}s", flush=True)


threads = [threading.Thread(target=worker, args=(w,)) for w in range(WORKERS)]
threading.Thread(target=reporter, daemon=True).start()
for t in threads:
    t.start()
for t in threads:
    t.join()
stop.set()
t = stats["times"]
print(f"BITTI: boots={stats['boots']} basarili={len(t)} takilma={stats['hangs']} ort={(sum(t)/len(t) if t else 0):.1f}s maks={(max(t) if t else 0):.1f}s", flush=True)
