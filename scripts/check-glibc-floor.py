#!/usr/bin/env python3
"""Fail when a Linux binary needs a newer glibc than a floor (default 2.28).

Reads each ELF file's dynamic symbol table (.dynsym), its symbol versions (.gnu.version) and its
version requirements (.gnu.version_r) directly, so it needs no external tools. The standard
library is enough; the script is self-contained and repository-neutral.

A binary fails when

* a non-weak undefined symbol is bound to a GLIBC_x.y version above the floor, or
* a GLIBC_x.y version requirement above the floor is not flagged weak (the dynamic loader refuses
  to start the program when such a version is missing).

Weak symbols bound to a newer version, for example a weak pidfd_getpid at GLIBC_2.39, do not stop
the program on an older glibc (the loader only prints a warning), so they are reported but do not
fail the check.

Inputs are ELF files, or archives that hold them: .tar.gz / .tgz / .tar, and .zip / .whl. Every
ELF member is checked; other members are skipped. Exit status: 0 all pass, 1 a binary is above the
floor, 2 usage error or unreadable input (an unreadable ELF is never reported as a pass).

usage: check-glibc-floor.py [--floor 2.28] PATH [PATH ...]
"""

from argparse import ArgumentParser
import io
from pathlib import Path
import re
import struct
import sys
import tarfile
import zipfile

DEFAULT_FLOOR = "2.28"
SHT_DYNSYM = 11
VER_FLG_WEAK = 0x2
STB_WEAK = 2


class FloorError(Exception):
    pass


def version_key(name: str) -> tuple[int, ...]:
    """GLIBC_2.28 -> (2, 28); 2.28 -> (2, 28)."""
    numbers = re.findall(r"\d+", name)
    if not numbers:
        raise FloorError(f"not a version: {name!r}")
    return tuple(int(n) for n in numbers)


def _section_name(data: bytes, base: int, offset: int) -> str:
    end = data.index(b"\0", base + offset)
    return data[base + offset:end].decode("ascii", "replace")


def read_requirements(data: bytes) -> dict:
    """Return the GLIBC requirements of one ELF image.

    {"symbols": [(symbol, version, weak)], "needs": [(version, weak_flag)]}; both lists hold only
    versions named GLIBC_*. An ELF with no version tables (a static binary) returns empty lists.
    """
    if data[:4] != b"\x7fELF":
        raise FloorError("not an ELF file")
    if data[4] != 2 or data[5] != 1:
        raise FloorError("only 64-bit little-endian ELF is supported")
    shoff, = struct.unpack_from("<Q", data, 0x28)
    shentsize, shnum, shstrndx = struct.unpack_from("<HHH", data, 0x3A)
    if shoff == 0 or shnum == 0:
        raise FloorError("no section headers")
    sections = []
    for index in range(shnum):
        name, kind, _flags, _addr, offset, size, link, info, _align, entsize = struct.unpack_from(
            "<IIQQQQIIQQ", data, shoff + index * shentsize)
        sections.append({"name": name, "type": kind, "offset": offset, "size": size,
                         "link": link, "info": info, "entsize": entsize})
    shstr = sections[shstrndx]
    by_name = {}
    for section in sections:
        by_name.setdefault(_section_name(data, shstr["offset"], section["name"]), section)
    dynsym = by_name.get(".dynsym")
    verneed = by_name.get(".gnu.version_r")
    versym = by_name.get(".gnu.version")
    if dynsym is None or verneed is None or versym is None:
        return {"symbols": [], "needs": []}
    if dynsym["type"] != SHT_DYNSYM:
        raise FloorError(".dynsym has an unexpected type")
    strtab = sections[dynsym["link"]]

    table: dict[int, tuple[str, bool]] = {}
    needs = []
    entry = verneed["offset"]
    for _ in range(verneed["info"]):
        _version, count, file_offset, aux_offset, next_entry = struct.unpack_from("<HHIII", data, entry)
        aux = entry + aux_offset
        for _ in range(count):
            _hash, flags, other, name_offset, next_aux = struct.unpack_from("<IHHII", data, aux)
            name = _section_name(data, strtab["offset"], name_offset)
            weak = bool(flags & VER_FLG_WEAK)
            table[other] = (name, weak)
            if name.startswith("GLIBC_"):
                needs.append((name, weak))
            aux += next_aux
        if next_entry == 0:
            break
        entry += next_entry

    symbols = []
    for index in range(1, dynsym["size"] // 24):
        name_offset, info, _other, shndx, _value, _size = struct.unpack_from(
            "<IBBHQQ", data, dynsym["offset"] + index * 24)
        raw, = struct.unpack_from("<H", data, versym["offset"] + 2 * index)
        raw &= 0x7FFF
        if shndx == 0 and raw in table and table[raw][0].startswith("GLIBC_"):
            symbols.append((_section_name(data, strtab["offset"], name_offset), table[raw][0],
                            (info >> 4) == STB_WEAK))
    return {"symbols": symbols, "needs": needs}


def evaluate(requirements: dict, floor: tuple[int, ...]) -> dict:
    """Highest non-weak and weak GLIBC versions, and the reasons the floor is exceeded."""
    nonweak = [(version_key(v), v, s) for s, v, weak in requirements["symbols"] if not weak]
    weak = [(version_key(v), v, s) for s, v, w in requirements["symbols"] if w]
    loader = [(version_key(v), v) for v, w in requirements["needs"] if not w]
    top_nonweak = max(nonweak, default=None)
    top_weak = max(weak, default=None)
    top_loader = max(loader, default=None)
    reasons = []
    if top_nonweak and top_nonweak[0] > floor:
        offenders = sorted({f"{s}@{v}" for k, v, s in nonweak if k > floor})
        reasons.append("non-weak symbols above the floor: " + ", ".join(offenders))
    if top_loader and top_loader[0] > floor:
        reasons.append(f"the loader requires {top_loader[1]} (version requirement not flagged weak)")
    return {
        "highest_nonweak_symbol": top_nonweak[1] if top_nonweak else None,
        "highest_weak_symbol": top_weak[1] if top_weak else None,
        "loader_floor": top_loader[1] if top_loader else None,
        "reasons": reasons,
    }


def elf_images(path: Path):
    """Yield (display name, bytes) for every ELF in a file or archive."""
    name = path.name.lower()
    if name.endswith((".tar.gz", ".tgz", ".tar")):
        with tarfile.open(path) as bundle:
            for member in bundle.getmembers():
                if member.isfile():
                    data = bundle.extractfile(member).read()
                    if data[:4] == b"\x7fELF":
                        yield f"{path.name}:{member.name}", data
    elif name.endswith((".zip", ".whl")):
        with zipfile.ZipFile(path) as bundle:
            for info in bundle.infolist():
                if not info.is_dir():
                    data = bundle.read(info)
                    if data[:4] == b"\x7fELF":
                        yield f"{path.name}:{info.filename}", data
    else:
        data = path.read_bytes()
        if data[:4] != b"\x7fELF":
            raise FloorError(f"{path} is not an ELF file or a supported archive")
        yield path.name, data


def check(paths: list[Path], floor_text: str, out=None) -> int:
    out = out or sys.stdout
    floor = version_key(floor_text)
    failed = False
    checked = 0
    for path in paths:
        found = False
        for display, data in elf_images(path):
            found = True
            checked += 1
            result = evaluate(read_requirements(data), floor)
            status = "FAIL" if result["reasons"] else "ok"
            print(f"{status:4} {display}: floor {floor_text}; highest non-weak "
                  f"{result['highest_nonweak_symbol'] or '-'}; highest weak "
                  f"{result['highest_weak_symbol'] or '-'}; loader "
                  f"{result['loader_floor'] or '-'}", file=out)
            for reason in result["reasons"]:
                print(f"     {reason}", file=out)
            failed = failed or bool(result["reasons"])
        if not found:
            raise FloorError(f"{path} holds no ELF file")
    if checked == 0:
        raise FloorError("no ELF file checked")
    return 1 if failed else 0


def main() -> int:
    parser = ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--floor", default=DEFAULT_FLOOR, help="highest allowed GLIBC version (default 2.28)")
    parser.add_argument("paths", nargs="+", type=Path)
    args = parser.parse_args()
    try:
        return check(args.paths, args.floor)
    except (FloorError, OSError, struct.error, tarfile.TarError, zipfile.BadZipFile, ValueError) as error:
        print(f"check-glibc-floor: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
