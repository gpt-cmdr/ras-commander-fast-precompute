#!/usr/bin/env python3
"""Print the RUSTFLAGS line that makes the Windows (MSVC) executables byte-reproducible.

Two things in a Windows build made two builds of the same source differ, and both are fixed here:

* The linker stamps the PE header, three debug-directory entries and the PDB signature with the
  build time and a random GUID. `-C link-arg=/Brepro` derives them from the file's content instead.
* Panic locations of dependencies embed the absolute path of the cargo registry, which is under the
  runner's work folder and changes with the runner instance. `--remap-path-prefix` rewrites it to a
  fixed name.

Nothing here changes what the program does. It is for Windows builds only; the Linux build does
not use it. The workflows append the output to GITHUB_ENV before they build:

    python scripts/windows-repro-flags.py >> "$GITHUB_ENV"
"""

import os
from pathlib import Path
import sys

LINKER_FLAGS = "-C link-arg=/Brepro"
REGISTRY_NAME = "cargo-home"


def rustflags(cargo_home, existing=""):
    """The RUSTFLAGS value for a Windows build, keeping any flags already set."""
    home = str(cargo_home)
    if not home or any(c.isspace() for c in home) or "=" in home:
        # RUSTFLAGS is split on spaces, so such a path cannot be remapped; fail instead of skipping it.
        raise ValueError(f"cannot remap a cargo home path with spaces or '=': {home!r}")
    parts = [existing.strip()] if existing.strip() else []
    parts += [LINKER_FLAGS, f"--remap-path-prefix={home}={REGISTRY_NAME}"]
    return " ".join(parts)


def main():
    home = os.environ.get("CARGO_HOME") or str(Path.home() / ".cargo")
    try:
        line = rustflags(home, os.environ.get("RUSTFLAGS", ""))
    except ValueError as err:
        print(err, file=sys.stderr)
        return 2
    print(f"RUSTFLAGS={line}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
