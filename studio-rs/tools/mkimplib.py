"""Make a MinGW-style import library (lib<name>.a) for a Windows system DLL from its export table.

Rust's self-contained gnullvm kit has no libopengl32.a; this writes one made of COFF "short import"
members (the format lld understands natively), so the build needs no Visual Studio or MinGW install.

usage: python mkimplib.py C:/Windows/System32/opengl32.dll out_dir
"""
import struct
import sys
from pathlib import Path


def exports(dll: bytes) -> list[str]:
    pe = struct.unpack_from("<I", dll, 0x3C)[0]
    assert dll[pe:pe + 4] == b"PE\0\0"
    nsec = struct.unpack_from("<H", dll, pe + 6)[0]
    opt = pe + 24
    magic = struct.unpack_from("<H", dll, opt)[0]
    dd = opt + (112 if magic == 0x20B else 96)
    exp_rva = struct.unpack_from("<I", dll, dd)[0]
    secs = opt + struct.unpack_from("<H", dll, pe + 20)[0]
    sections = [struct.unpack_from("<8sIIII", dll, secs + 40 * i) for i in range(nsec)]

    def off(rva):
        for _, vsize, va, rawsize, raw in sections:
            if va <= rva < va + max(vsize, rawsize):
                return rva - va + raw
        raise ValueError(hex(rva))

    e = off(exp_rva)
    n_names, _, names_rva = struct.unpack_from("<III", dll, e + 24)[0], 0, struct.unpack_from("<I", dll, e + 32)[0]
    out = []
    for i in range(n_names):
        p = off(struct.unpack_from("<I", dll, off(names_rva) + 4 * i)[0])
        out.append(dll[p:dll.index(b"\0", p)].decode())
    return out


def short_import(sym: str, dll: str) -> bytes:
    data = sym.encode() + b"\0" + dll.encode() + b"\0"
    # Sig1=0, Sig2=0xFFFF, Version=0, Machine=AMD64, TimeDateStamp, SizeOfData, Hint, Type=CODE|NAME<<2
    return struct.pack("<HHHHIIHH", 0, 0xFFFF, 0, 0x8664, 0, len(data), 0, 1 << 2) + data


def member(name: str, body: bytes) -> bytes:
    hdr = f"{name:<16}{0:<12}{0:<6}{0:<6}{644:<8}{len(body):<10}`\n".encode()
    assert len(hdr) == 60
    return hdr + body + (b"\n" if len(body) % 2 else b"")


def main(dll_path: str, out_dir: str):
    raw = Path(dll_path).read_bytes()
    dll = Path(dll_path).name.lower()
    names = exports(raw)
    bodies = [short_import(n, dll) for n in names]
    syms = [(f"__imp_{n}", i) for i, n in enumerate(names)] + [(n, i) for i, n in enumerate(names)]
    table_size = 4 + 4 * len(syms) + sum(len(s) + 1 for s, _ in syms)
    first = 8 + 60 + table_size + (table_size % 2)
    offsets, at = [], first
    for b in bodies:
        offsets.append(at)
        at += 60 + len(b) + (len(b) % 2)
    table = struct.pack(">I", len(syms)) + b"".join(struct.pack(">I", offsets[i]) for _, i in syms) \
        + b"".join(s.encode() + b"\0" for s, _ in syms)
    out = b"!<arch>\n" + member("/", table) + b"".join(member(dll + "/", b) for b in bodies)
    dest = Path(out_dir) / f"lib{Path(dll).stem}.a"
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(out)
    print(f"{dest}: {len(names)} exports")


if __name__ == "__main__":
    main(*sys.argv[1:3])
