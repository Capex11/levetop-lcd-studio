"""LEVETOP LT168B USB bootloader: write and verify the external SPI NAND (W25N01GV).

Protocol from static analysis of LEVETOP's LT_Uart_GUI V3.53B (see docs/RECOVERY.md). The updater was never run.

Enter the bootloader: hold the button on the back while plugging in (COM port, USB VID_EEEF&PID_268A).

    python tools/lt168_boot.py info                      # identify + flash id (read-only)
    python tools/lt168_boot.py crc ADDR LEN [FILE]       # device CRC of a flash range (read-only)
    python tools/lt168_boot.py write FILE --yes [--len N]  # K/0x32 + 'l' pages from address 0 + CRC check

Never sent: K/0x31, 'L', 'J', 'N', 'H', 'I' (MCU/bootloader updates), 'h' (whole-chip erase), 'O'.
"""
import ctypes
import os
import struct
import sys
import time
import winreg
import zlib
from ctypes import wintypes as wt

k32 = ctypes.WinDLL("kernel32", use_last_error=True)


class COMMTIMEOUTS(ctypes.Structure):
    _fields_ = [(n, wt.DWORD) for n in ("ReadIntervalTimeout", "ReadTotalTimeoutMultiplier", "ReadTotalTimeoutConstant",
                                        "WriteTotalTimeoutMultiplier", "WriteTotalTimeoutConstant")]


def find_port() -> str:
    path = r"SYSTEM\CurrentControlSet\Enum\USB\VID_EEEF&PID_268A"
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, path) as k:
        inst = winreg.EnumKey(k, 0)
    with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, path + "\\" + inst + r"\Device Parameters") as k:
        return winreg.QueryValueEx(k, "PortName")[0]


class Port:
    def __init__(self, name: str):
        k32.CreateFileW.restype = wt.HANDLE
        self.h = k32.CreateFileW("\\\\.\\" + name, 0xC0000000, 0, None, 3, 0, None)
        if self.h in (None, wt.HANDLE(-1).value):
            raise OSError(f"cannot open {name} (error {ctypes.get_last_error()})")
        to = COMMTIMEOUTS(0, 0, 200, 0, 2000)
        k32.SetCommTimeouts(self.h, ctypes.byref(to))
        k32.PurgeComm(self.h, 0x000F)

    def write(self, data: bytes):
        n = wt.DWORD()
        if not k32.WriteFile(self.h, data, len(data), ctypes.byref(n), None) or n.value != len(data):
            raise OSError(f"write failed ({ctypes.get_last_error()})")

    def read(self, want: int = 64, timeout: float = 3.0, settle: float | None = None) -> bytes:
        """Read up to `want` bytes; with `settle`, return once data has arrived and nothing more came for `settle` s."""
        out = b""
        end = time.monotonic() + timeout
        buf = ctypes.create_string_buffer(4096)
        last = None
        while len(out) < want and time.monotonic() < end:
            if settle is not None and out and last is not None and time.monotonic() - last >= settle:
                break
            n = wt.DWORD()
            k32.ReadFile(self.h, buf, want - len(out), ctypes.byref(n), None)
            if n.value:
                last = time.monotonic()
            out += buf.raw[:n.value]
        return out

    def close(self):
        k32.CloseHandle(self.h)

CHIP = 0x1971168B


def crc0(b: bytes) -> int:
    return zlib.crc32(b, 0xFFFFFFFF) ^ 0xFFFFFFFF


def pad(b: bytes) -> bytes:
    assert len(b) <= 64
    return b + bytes(64 - len(b))


def k_packet(sub: int, flash_len: int = 0) -> tuple[bytes, int]:
    assert sub in (0x30, 0x32), "K/0x31 (MCU update) is never sent"
    nonce = int(time.time()) & 0xFFFFFFFF
    p = bytearray(64)
    p[0:4] = bytes([0x4B, sub]) + b"LT"
    p[4:8] = struct.pack("<I", nonce)
    p[8:12] = struct.pack("<I", CHIP)
    p[8:12] = struct.pack("<I", crc0(bytes(p[0:12])))
    p[12:14] = b"\xE8\x17"
    p[16] = 0x7F
    p[20:24] = struct.pack("<I", flash_len)
    p[32:36] = struct.pack("<I", crc0(bytes(p[0:32])))
    return bytes(p), nonce


def connect(p: Port, sub: int, flash_len: int = 0) -> bytes:
    pkt, nonce = k_packet(sub, flash_len)
    p.read(4096, timeout=0.05)
    p.write(pkt)
    r = p.read(64, timeout=2, settle=0.05)
    proof = crc0(bytes([0x4B, sub]) + b"LT" + struct.pack("<I", nonce) + struct.pack("<I", CHIP) + b"POTL")
    ok = r[:1] == b"K" and len(r) >= 5 and struct.unpack("<I", r[1:5])[0] == proof
    print(f"K/{sub:#04x}: {r[:24].hex(' ')}  proof {'OK (LT168B)' if ok else 'MISMATCH'}")
    if ok and len(r) >= 19:
        print(f"  boot version {struct.unpack('<I', r[9:13])[0]:#010x}, mode bytes {r[13:17].hex(' ')}, framing {r[17:19]!r}")
    if not ok:
        sys.exit("identify failed; button-replug the screen and retry")
    return r


def flash_id(p: Port) -> bytes:
    for sel in (0, 1):
        p.write(pad(bytes([0x6D, 0x01, sel])))
        r = p.read(64, timeout=4, settle=0.05)
        print(f"flash id (sel {sel}): {r[:6].hex(' ')}")
        if r[:4] == bytes.fromhex("7d21aaef"):
            return r
    sys.exit("W25N01GV not detected; stopping")


def nand_mode(p: Port):
    p.write(pad(bytes([0x6F, 0x02])))
    r = p.read(64, timeout=3, settle=0.05)
    print(f"set NAND ('o' 02): {r[:4].hex(' ')}")
    if r[:1] != b"\x7f":
        sys.exit("NAND mode not confirmed; stopping")


def flash_crc(p: Port, addr: int, length: int, expect: int = 0) -> int | None:
    b = struct.pack("<BIII", 0x6E, addr, length, expect)
    p.write(pad(b + struct.pack("<I", crc0(b))))
    end = time.monotonic() + 30 + length / 1e6 * 35
    while time.monotonic() < end:
        r = p.read(64, timeout=5, settle=0.05)
        if not r:
            continue
        if r[0] != 0x7E:
            print(f"  unexpected crc reply {r[:8].hex(' ')}")
            return None
        if r[1] == 0x30:
            continue  # progress
        val = struct.unpack("<I", r[2:6])[0]
        print(f"  crc reply status {chr(r[1])!r}: {val:#010x}")
        return val
    print("  crc: timed out")
    return None


def write(p: Port, img: bytes):
    t0 = time.monotonic()
    tog = 0
    for addr in range(0, len(img), 0x800):
        data = img[addr:addr + 0x800]
        head = struct.pack("<BIBH", 0x6C, addr, tog, len(data)) + data
        pkt = head + struct.pack("<I", crc0(head))
        for attempt in range(3):
            p.write(pkt)
            r = p.read(64, timeout=3, settle=0.02)
            if r[:1] == b"|" and len(r) > 1 and (r[1] if r[1] < 128 else r[1] - 256) <= 1:
                break
            print(f"  page 0x{addr:06X}: reply {r[:6].hex(' ') if r else 'nothing'} (attempt {attempt + 1})", flush=True)
        else:
            sys.exit(f"STOPPED at 0x{addr:06X}")
        tog ^= 1
        if addr % 0x10000 == 0:
            print(f"  0x{addr:06X}  {time.monotonic() - t0:5.1f}s  ack {r[:4].hex(' ')}", flush=True)
    print(f"wrote 0x0-0x{len(img) - 1:X} in {time.monotonic() - t0:.1f}s")


def main():
    cmd = sys.argv[1] if len(sys.argv) > 1 else "info"
    p = Port(find_port())
    if cmd == "info":
        connect(p, 0x30)
        flash_id(p)
    elif cmd == "crc":
        addr, length = int(sys.argv[2], 0), int(sys.argv[3], 0)
        connect(p, 0x30)
        flash_id(p)
        nand_mode(p)
        got = flash_crc(p, addr, length)
        if len(sys.argv) > 4 and got is not None:
            for f in sys.argv[4:]:
                d = open(f, "rb").read()[addr:addr + length]
                print(f"  {os.path.basename(f)}: {crc0(d):#010x}{'  <== MATCH' if crc0(d) == got else ''}")
            print(f"  erased (FF): {crc0(b'\xff' * length):#010x}{'  <== MATCH' if crc0(b'\xff' * length) == got else ''}")
    elif cmd == "write":
        if "--yes" not in sys.argv:
            sys.exit("add --yes to write")
        img = open(sys.argv[2], "rb").read()
        n = int(sys.argv[sys.argv.index("--len") + 1], 0) if "--len" in sys.argv else 0x20000
        img = img[:n]
        assert img[0x19E00:0x19E08] == b"LCDSTUD1" or n <= 0x19E00 or "--any" in sys.argv
        connect(p, 0x30, len(img))
        connect(p, 0x32, len(img))
        flash_id(p)
        nand_mode(p)
        write(p, img)
        got = flash_crc(p, 0, len(img), crc0(img))
        print("VERIFIED: device CRC matches the image" if got == crc0(img) else
              f"CRC MISMATCH: device {got}, image {crc0(img):#010x}")
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
