#!/usr/bin/env python3
"""DHCP kira yenileme testi. QEMU'nun `dgram` ağına (her datagram bir Ethernet çerçevesi) bağlı, Python'da yazılmış küçük bir
L2 uç noktası ARP'a ve DHCP'ye yanıt verir. Kira 8 sn: T1 = 4 sn'de istemcinin sunucuya DOĞRUDAN (unicast, ciaddr dolu)
REQUEST göndermesi, ACK ile kiranın yenilenmesi, ikinci yenileme, NAK gelince yeniden keşfetme (DISCOVER, yeni adres) ve
sunucu sustuğunda kira dolunca adresin bırakılması sınanır.
Kullanım: python3 -I tests/dhcp_renew_test.py"""
import socket
import struct
import sys
import threading
import time

sys.path.insert(0, __file__.rsplit("/", 1)[0])
from harness import Shell  # noqa: E402

SERVER_MAC = bytes.fromhex("020000000001")
SERVER_IP = bytes([10, 77, 0, 1])
BROADCAST_MAC = b"\xff" * 6
LEASE = 8
failures = 0


def check(name, ok, detail=""):
    global failures
    print(("[ok]   " if ok else "[HATA] ") + name + (f"  {detail}" if detail and not ok else ""), flush=True)
    if not ok:
        failures += 1


def free_port():
    probe = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    probe.bind(("127.0.0.1", 0))
    port = probe.getsockname()[1]
    probe.close()
    return port


def checksum(data):
    if len(data) % 2:
        data += b"\0"
    total = sum(struct.unpack(f">{len(data) // 2}H", data))
    while total >> 16:
        total = (total & 0xFFFF) + (total >> 16)
    return ~total & 0xFFFF


QEMU_PORT = free_port()
MY_PORT = free_port()
sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
sock.bind(("127.0.0.1", MY_PORT))

state = {"mode": "normal", "next_ip": 50, "events": [], "leases": {}}
lock = threading.Lock()


def send_frame(destination_mac, ethertype, payload):
    sock.sendto(destination_mac + SERVER_MAC + struct.pack(">H", ethertype) + payload, ("127.0.0.1", QEMU_PORT))


def udp_ip(src_ip, dst_ip, sport, dport, data):
    udp = struct.pack(">HHHH", sport, dport, 8 + len(data), 0) + data
    header = struct.pack(">BBHHHBBH4s4s", 0x45, 0, 20 + len(udp), 0, 0x4000, 64, 17, 0, src_ip, dst_ip)
    header = header[:10] + struct.pack(">H", checksum(header)) + header[12:]
    return header + udp


def dhcp_reply(kind, xid, guest_mac, yiaddr, flags, ciaddr=b"\0" * 4):
    options = b"\x35\x01" + bytes([kind])
    if kind != 6:
        options += b"\x01\x04" + bytes([255, 255, 255, 0]) + b"\x03\x04" + SERVER_IP + b"\x06\x04" + SERVER_IP
        options += b"\x33\x04" + struct.pack(">I", LEASE)
    options += b"\x36\x04" + SERVER_IP + b"\xff"
    body = struct.pack(">BBBBIHH4s4s4s4s16s64s128s4s", 2, 1, 6, 0, xid, 0, flags, ciaddr, yiaddr if kind != 6 else b"\0" * 4, SERVER_IP, b"\0" * 4, guest_mac + b"\0" * 10, b"", b"", b"\x63\x82\x53\x63")
    return body + options


def handle(frame):
    destination, source, ethertype = frame[:6], frame[6:12], struct.unpack(">H", frame[12:14])[0]
    payload = frame[14:]
    if ethertype == 0x0806 and payload[24:28] == SERVER_IP and payload[6:8] == b"\x00\x01":  # ARP isteği: sunucu adresi
        reply = struct.pack(">HHBBH", 1, 0x0800, 6, 4, 2) + SERVER_MAC + SERVER_IP + payload[8:14] + payload[14:18]
        send_frame(source, 0x0806, reply)
        return
    if ethertype != 0x0800 or payload[9] != 17 or struct.unpack(">H", payload[22:24])[0] != 67:
        return
    ihl = (payload[0] & 0xF) * 4
    dst_ip = payload[16:20]
    dhcp = payload[ihl + 8 :]
    xid = struct.unpack(">I", dhcp[4:8])[0]
    flags = struct.unpack(">H", dhcp[10:12])[0]
    ciaddr = dhcp[12:16]
    guest_mac = dhcp[28:34]
    options = {}
    index = 240
    while index < len(dhcp) and dhcp[index] != 255:
        if dhcp[index] == 0:
            index += 1
            continue
        options[dhcp[index]] = dhcp[index + 2 : index + 2 + dhcp[index + 1]]
        index += 2 + dhcp[index + 1]
    kind = options.get(53, b"\0")[0]
    with lock:
        state["events"].append(
            {"t": time.time(), "kind": kind, "ciaddr": socket.inet_ntoa(ciaddr), "unicast": destination == SERVER_MAC and dst_ip == SERVER_IP, "mode": state["mode"]}
        )
        mode = state["mode"]
        if mode == "silent":
            return
        if kind == 1:  # DISCOVER -> OFFER
            ip = bytes([10, 77, 0, state["next_ip"]])
            state["next_ip"] += 1
            state["leases"][guest_mac] = ip
            reply = dhcp_reply(2, xid, guest_mac, ip, flags)
            send_frame(BROADCAST_MAC, 0x0800, udp_ip(SERVER_IP, b"\xff" * 4, 67, 68, reply))
        elif kind == 3:  # REQUEST -> ACK ya da NAK
            renewing = ciaddr != b"\0" * 4
            if mode == "nak" and renewing:
                reply = dhcp_reply(6, xid, guest_mac, b"\0" * 4, flags)
                send_frame(guest_mac, 0x0800, udp_ip(SERVER_IP, ciaddr, 67, 68, reply))
                state["mode"] = "normal"
                return
            ip = ciaddr if renewing else state["leases"].get(guest_mac, bytes([10, 77, 0, 50]))
            reply = dhcp_reply(5, xid, guest_mac, ip, flags, ciaddr)
            if renewing:
                send_frame(guest_mac, 0x0800, udp_ip(SERVER_IP, ip, 67, 68, reply))
            else:
                send_frame(BROADCAST_MAC, 0x0800, udp_ip(SERVER_IP, b"\xff" * 4, 67, 68, reply))


def serve():
    while True:
        try:
            frame, _ = sock.recvfrom(2048)
        except OSError:
            return
        if len(frame) > 14:
            try:
                handle(frame)
            except Exception as error:  # test sunucusu çökmesin
                print("sunucu hatasi:", error, flush=True)


threading.Thread(target=serve, daemon=True).start()

netdev = f"dgram,id=net0,local.type=inet,local.host=127.0.0.1,local.port={QEMU_PORT},remote.type=inet,remote.host=127.0.0.1,remote.port={MY_PORT}"
shell = Shell(env={"QEMU_NETDEV": netdev})
boot_log = shell.clean().decode(errors="replace")
check("acilista dhcp adresi aldi (10.77.0.50, kira 8 sn)", f"dhcp: ip 10.77.0.50, maske 255.255.255.0, ag gecidi 10.77.0.1, dns 10.77.0.1, kira {LEASE} sn" in boot_log,
      next((line for line in boot_log.splitlines() if "dhcp" in line), "dhcp satiri yok"))


def events(kind):
    with lock:
        return [event for event in state["events"] if event["kind"] == kind]


def wait_console(pattern, timeout):
    shell.wait_for(pattern, timeout, 0)


# ---- 1. yenileme: T1 = 4 sn, unicast REQUEST, ciaddr dolu ----
wait_console(rb"dhcp: kira yenilendi", 20)
renewals = [event for event in events(3) if event["ciaddr"] == "10.77.0.50"]
check("T1'de yenileme REQUEST'i geldi (ciaddr = 10.77.0.50)", len(renewals) >= 1, str(state["events"]))
check("yenileme sunucuya dogrudan (unicast) gitti", bool(renewals) and renewals[0]["unicast"], str(renewals[:1]))
first_request = events(3)[0]
check("yenileme ilk kiradan ~4 sn sonra (T1 = kiranin yarisi)", bool(renewals) and 2.5 <= renewals[0]["t"] - first_request["t"] <= 7, f"{renewals[0]['t'] - first_request['t'] if renewals else None}")
segment = shell.run(b"ifconfig", ["ip 10.77.0.50", f"kira {LEASE} sn"])

# ---- 2. ikinci yenileme (kira yenilenince sayaç yeniden başlar) ----
wait_console(rb"dhcp: kira yenilendi[\s\S]*dhcp: kira yenilendi", 20)
check("ikinci yenileme de oldu", len([e for e in events(3) if e["ciaddr"] == "10.77.0.50"]) >= 2)

# ---- 3. NAK: adres bırakılır, yeniden keşif ----
with lock:
    state["mode"] = "nak"
mark = len(shell.clean())
shell.wait_for(rb"dhcp: kira reddedildi", 20, mark)
shell.wait_for(rb"dhcp: ip 10\.77\.0\.5[1-9]", 30, mark)
check("NAK sonrasi yeniden DISCOVER yapildi ve yeni adres alindi", len(events(1)) >= 2 and "10.77.0.51" in shell.clean().decode(errors="replace"))
shell.run(b"ifconfig", ["ip 10.77.0.51"])

# ---- 4. sunucu susar: kira dolar ----
with lock:
    state["mode"] = "silent"
mark = len(shell.clean())
shell.wait_for(rb"dhcp: kira doldu", 40, mark)
check("sunucu susunca kira doldu ve adres birakildi", True)

shell.proc.kill()
sys.exit(1 if failures else 0)
