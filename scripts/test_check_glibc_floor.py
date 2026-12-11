"""Self-test for check-glibc-floor.py: crafted ELF images with known GLIBC symbol versions."""

import importlib.util
import io
from pathlib import Path
import struct
import tarfile
import tempfile
import unittest
import zipfile

SPEC = importlib.util.spec_from_file_location("check_glibc_floor", Path(__file__).with_name("check-glibc-floor.py"))
floor = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(floor)


def build_elf(symbols, needs):
    """A minimal 64-bit little-endian ELF with the sections the checker reads.

    symbols: [(name, version, weak)] undefined dynamic symbols bound to a GLIBC version.
    needs: [(version, weak_flag)] version requirements of libc.so.6.
    """
    names = []
    for _, version, _ in symbols:
        if version not in [v for v, _ in needs]:
            raise AssertionError("symbol version missing from needs")
    dynstr = bytearray(b"\0")

    def add(text):
        offset = len(dynstr)
        dynstr.extend(text.encode() + b"\0")
        return offset

    libc = add("libc.so.6")
    other_index = {}
    aux = bytearray()
    for position, (version, weak) in enumerate(needs):
        other = 2 + position
        other_index[version] = other
        last = position == len(needs) - 1
        aux += struct.pack("<IHHII", 0, 0x2 if weak else 0, other, add(version), 0 if last else 16)
    verneed = struct.pack("<HHIII", 1, len(needs), libc, 16, 0) + bytes(aux)

    dynsym = bytearray(24)  # the null symbol
    versym = bytearray(struct.pack("<H", 0))
    for name, version, weak in symbols:
        info = ((2 if weak else 1) << 4) | 2
        dynsym += struct.pack("<IBBHQQ", add(name), info, 0, 0, 0, 0)
        versym += struct.pack("<H", other_index[version])

    shstr = bytearray(b"\0")
    section_names = {}
    for name in (".dynsym", ".dynstr", ".gnu.version", ".gnu.version_r", ".shstrtab"):
        section_names[name] = len(shstr)
        shstr += name.encode() + b"\0"

    header = 64
    body = bytearray()
    placed = {}

    def place(key, blob):
        placed[key] = (header + len(body), len(blob))
        body.extend(blob)

    place("dynsym", bytes(dynsym))
    place("dynstr", bytes(dynstr))
    place("versym", bytes(versym))
    place("verneed", verneed)
    place("shstr", bytes(shstr))
    shoff = header + len(body)

    def section(name, kind, key, link=0, info=0, entsize=0):
        offset, size = placed[key] if key else (0, 0)
        return struct.pack("<IIQQQQIIQQ", section_names.get(name, 0), kind, 0, 0, offset, size, link, info, 1, entsize)

    sections = [
        section("", 0, None),
        section(".dynsym", 11, "dynsym", link=2, info=1, entsize=24),
        section(".dynstr", 3, "dynstr"),
        section(".gnu.version", 0x6FFFFFFF, "versym", link=1, entsize=2),
        section(".gnu.version_r", 0x6FFFFFFE, "verneed", link=2, info=1),
        section(".shstrtab", 3, "shstr"),
    ]
    ident = b"\x7fELF" + bytes([2, 1, 1, 0]) + bytes(8)
    elf = ident + struct.pack("<HHIQQQIHHHHHH", 3, 62, 1, 0, 0, shoff, 0, 64, 0, 0, 64, len(sections), 5)
    assert len(elf) == header
    return elf + bytes(body) + b"".join(sections)


# A shape like the 0.1.0 CI tarball: hypot at 2.35 is the highest non-weak symbol; 2.39 is weak only.
HIGH = build_elf(
    [("hypot", "GLIBC_2.35", False), ("pidfd_getpid", "GLIBC_2.39", True), ("memcpy", "GLIBC_2.14", False)],
    [("GLIBC_2.14", False), ("GLIBC_2.35", False), ("GLIBC_2.39", True)],
)
# A shape like the zig build at 2.28: statx at 2.28 (weak), everything else at or below 2.17.
LOW = build_elf(
    [("clock_gettime", "GLIBC_2.17", False), ("statx", "GLIBC_2.28", True)],
    [("GLIBC_2.17", False), ("GLIBC_2.28", False)],
)
# Weak symbol above the floor but the requirement itself is not weak: the loader refuses it.
LOADER = build_elf([("getrandom", "GLIBC_2.25", True)], [("GLIBC_2.25", False)])


class FloorTests(unittest.TestCase):
    def evaluate(self, image, text="2.28"):
        return floor.evaluate(floor.read_requirements(image), floor.version_key(text))

    def test_reads_the_highest_nonweak_and_weak_versions(self):
        result = self.evaluate(HIGH)
        self.assertEqual(result["highest_nonweak_symbol"], "GLIBC_2.35")
        self.assertEqual(result["highest_weak_symbol"], "GLIBC_2.39")
        self.assertEqual(result["loader_floor"], "GLIBC_2.35")

    def test_a_nonweak_symbol_above_the_floor_fails(self):
        result = self.evaluate(HIGH)
        self.assertTrue(any("hypot@GLIBC_2.35" in reason for reason in result["reasons"]))

    def test_the_same_binary_passes_at_its_own_floor(self):
        self.assertEqual(self.evaluate(HIGH, "2.35")["reasons"], [])

    def test_a_weak_symbol_above_the_floor_does_not_fail(self):
        weak_only = build_elf([("pidfd_getpid", "GLIBC_2.39", True)], [("GLIBC_2.39", True)])
        result = self.evaluate(weak_only)
        self.assertEqual(result["reasons"], [])
        self.assertEqual(result["highest_weak_symbol"], "GLIBC_2.39")
        self.assertIsNone(result["highest_nonweak_symbol"])

    def test_a_2_28_build_passes_the_default_floor(self):
        result = self.evaluate(LOW)
        self.assertEqual(result["reasons"], [])
        self.assertEqual(result["highest_nonweak_symbol"], "GLIBC_2.17")
        self.assertEqual(result["highest_weak_symbol"], "GLIBC_2.28")

    def test_a_requirement_the_loader_enforces_fails_even_for_a_weak_symbol(self):
        result = self.evaluate(LOADER, "2.20")
        self.assertTrue(any("loader requires GLIBC_2.25" in reason for reason in result["reasons"]))
        self.assertEqual(self.evaluate(LOADER, "2.25")["reasons"], [])

    def test_versions_compare_numerically(self):
        self.assertGreater(floor.version_key("GLIBC_2.100"), floor.version_key("GLIBC_2.28"))
        self.assertLess(floor.version_key("2.9"), floor.version_key("2.28"))

    def test_command_line_exit_codes_and_archives(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "high").write_bytes(HIGH)
            (root / "low").write_bytes(LOW)
            with tarfile.open(root / "bundle.tar.gz", "w:gz") as bundle:
                for name, blob in (("pkg/high", HIGH), ("pkg/README.md", b"text")):
                    info = tarfile.TarInfo(name)
                    info.size = len(blob)
                    bundle.addfile(info, io.BytesIO(blob))
            with zipfile.ZipFile(root / "wheel.whl", "w") as bundle:
                bundle.writestr("scripts/low", LOW)
            sink = io.StringIO()
            self.assertEqual(floor.check([root / "low", root / "wheel.whl"], "2.28", sink), 0)
            self.assertIn("ok", sink.getvalue())
            sink = io.StringIO()
            self.assertEqual(floor.check([root / "high"], "2.28", sink), 1)
            self.assertIn("FAIL", sink.getvalue())
            sink = io.StringIO()
            self.assertEqual(floor.check([root / "bundle.tar.gz"], "2.28", sink), 1)
            self.assertIn("bundle.tar.gz:pkg/high", sink.getvalue())

    def test_unreadable_input_is_never_a_pass(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "notes.txt").write_text("not an elf")
            with self.assertRaises(floor.FloorError):
                floor.check([root / "notes.txt"], "2.28", io.StringIO())
            (root / "empty.tar.gz").write_bytes(b"")
            with self.assertRaises(Exception):
                floor.check([root / "empty.tar.gz"], "2.28", io.StringIO())


if __name__ == "__main__":
    unittest.main()
