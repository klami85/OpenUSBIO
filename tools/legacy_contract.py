"""Generate the forwarding contract from either exact reference EyeOne SDK."""
import argparse
import hashlib
import pathlib
import re
import struct

REFERENCE_SHA256 = "ce535569400464d9d64222ff1ac49cacdd6bb06703dca1f1e749f6daed520a9f"
ORIGINAL_MODULE = "OpenUSBIO_legacy_original64"
REFERENCE_SHA256_X86 = "95a7e63fd4663eaa361d6a78242ad000f8bb44d1c1b62e46453c84a0d69469b4"
PROFILES = {
    REFERENCE_SHA256: (0x8664, 0x20b, 112, "EyeOne64", ORIGINAL_MODULE),
    REFERENCE_SHA256_X86: (0x14c, 0x10b, 96, "EyeOne", "OpenUSBIO_legacy_original32"),
}


def profile(data):
    result = PROFILES.get(hashlib.sha256(data).hexdigest())
    if result is None:
        raise ValueError("Unknown EyeOne reference; inspect its ABI separately")
    return result


def exports(data):
    machine, magic, directories, _, _ = profile(data)
    u16 = lambda p: struct.unpack_from("<H", data, p)[0]
    u32 = lambda p: struct.unpack_from("<I", data, p)[0]
    pe = u32(0x3c)
    if data[:2] != b"MZ" or data[pe:pe+4] != b"PE\0\0" or u16(pe+4) != machine:
        raise ValueError("Unexpected PE machine")
    opt = pe+24
    if u16(opt) != magic:
        raise ValueError("Unexpected PE optional header")
    sections = []
    start = opt+u16(pe+20)
    for i in range(u16(pe+6)):
        p = start+40*i
        vs, va, rs, raw = struct.unpack_from("<IIII", data, p+8)
        sections.append((va, vs, raw, rs, u32(p+36)))

    def location(rva, size=1):
        for va, vs, raw, rs, flags in sections:
            if va <= rva and rva-va+size <= min(vs, rs):
                pos = raw+rva-va
                if pos+size <= len(data):
                    return pos, flags
        raise ValueError(f"Invalid RVA {rva:#x}")

    er, es = struct.unpack_from("<II", data, opt+directories)
    p, _ = location(er, 40)
    base, nf, nn, fa, na, oa = struct.unpack_from("<IIIIII", data, p+16)
    if (base, nf, nn) != (3, 531, 531):
        raise ValueError("Unexpected export table")
    f, _ = location(fa, 4*nf)
    n, _ = location(na, 4*nn)
    o, _ = location(oa, 2*nn)
    result = {}
    for i in range(nn):
        index = u16(o+2*i)
        if index >= nf or index in result:
            raise ValueError("Unexpected ordinal mapping")
        rva = u32(f+4*index)
        if er <= rva < er+es or not location(rva)[1] & 0x20000000:
            raise ValueError("Expected code export, not data or forwarder")
        name_pos, _ = location(u32(n+4*i))
        name = data[name_pos:data.index(b"\0", name_pos)].decode("ascii")
        pattern = r"[A-Za-z_][A-Za-z0-9_]*" if machine == 0x8664 else r"[A-Za-z_][A-Za-z0-9_]*(?:@\d+)?"
        if not re.fullmatch(pattern, name):
            raise ValueError("Unexpected export name")
        result[index] = (base+index, name, rva)
    rows = sorted(result.values())
    if len({r[1] for r in rows}) != 531:
        raise ValueError("Duplicate export name")
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dll", type=pathlib.Path)
    parser.add_argument("out", type=pathlib.Path)
    args = parser.parse_args()
    data = args.dll.read_bytes()
    _, _, _, library, original_module = profile(data)
    rows = exports(data)
    args.out.mkdir(parents=True, exist_ok=True)
    definition = f"LIBRARY {library}\nEXPORTS\n" + "".join(
        f"    {name}={original_module}.{name} @{ordinal}\n"
        for ordinal, name, _ in rows)
    table = "ordinal\tname\trva\n" + "".join(
        f"{ordinal}\t{name}\t0x{rva:08X}\n" for ordinal, name, rva in rows)
    (args.out / f"{library}.def").write_text(definition, encoding="ascii", newline="\n")
    (args.out / f"{library}.exports.tsv").write_text(table, encoding="ascii", newline="\n")
    print(f"{len(rows)} named code exports; ordinals {rows[0][0]}-{rows[-1][0]}; "
          f"{len({r[2] for r in rows})} distinct RVAs")


if __name__ == "__main__":
    main()
