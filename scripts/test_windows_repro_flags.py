"""Self-test for windows-repro-flags.py."""

import importlib.util
from pathlib import Path
import unittest

SPEC = importlib.util.spec_from_file_location("windows_repro_flags", Path(__file__).with_name("windows-repro-flags.py"))
flags = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(flags)


class RustflagsTests(unittest.TestCase):
    def test_reproducible_link_and_registry_remap(self):
        value = flags.rustflags(r"C:\actions-runner\jit\11\cargo")
        self.assertEqual(
            value,
            r"-C link-arg=/Brepro --remap-path-prefix=C:\actions-runner\jit\11\cargo=cargo-home",
        )

    def test_existing_flags_are_kept_first(self):
        value = flags.rustflags(r"C:\cargo", "-D warnings")
        self.assertTrue(value.startswith("-D warnings -C link-arg=/Brepro "))

    def test_a_path_that_cannot_be_remapped_is_an_error(self):
        for bad in ("", r"C:\Program Files\cargo", r"C:\a=b"):
            with self.assertRaises(ValueError):
                flags.rustflags(bad)


if __name__ == "__main__":
    unittest.main()
