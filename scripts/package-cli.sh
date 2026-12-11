#!/usr/bin/env bash
# Build the release command-line archive: fast-precompute and fast-precompute-hdf-writer plus the
# licence, notices, README, changelog and docs. One archive per platform (zip on Windows, tar.gz
# elsewhere) is written to dist/. release.yml and wheel-smoke.yml both call this script, so a pull
# request builds the archive exactly as a release does.
#
# usage: scripts/package-cli.sh LABEL PLATFORM TARGET [SUFFIX]
#   LABEL     release tag (v0.1.0) or a CI label
#   PLATFORM  windows-x86_64 or linux-x86_64
#   TARGET    Rust target triple (x86_64-unknown-linux-gnu is built with cargo-zigbuild at glibc 2.28)
#   SUFFIX    .exe on Windows, empty elsewhere
set -euo pipefail
label=$1
platform=$2
target=$3
suffix=${4:-}

# Linux x86_64 is built through zig against glibc 2.28, so the archive runs wherever the wheel does
# (the wheel is built the same way, manylinux_2_28; release.yml and wheel-smoke.yml). A native build
# on the runner needs the runner's glibc (2.35 on the CI image), and the loader refuses it on older
# systems. The zig and cargo-zigbuild versions are pinned; ziglang matches the wheel step.
ZIGLANG_VERSION=0.15.2
CARGO_ZIGBUILD_VERSION=0.24.1
GLIBC_FLOOR=2.28
target_dir=${CARGO_TARGET_DIR:-target}

if [ "$target" = "x86_64-unknown-linux-gnu" ]; then
  mkdir -p "$target_dir"
  tools="$(cd "$target_dir" && pwd)/zig-tools"
  mkdir -p "$tools"
  if [ ! -x "$tools/py/ziglang/zig" ] || [ ! -d "$tools/py/ziglang-${ZIGLANG_VERSION}.dist-info" ]; then
    py=${PYTHON:-python3}
    command -v "$py" >/dev/null 2>&1 || py=python
    rm -rf "$tools/py"
    "$py" -m pip install --quiet --target "$tools/py" "ziglang==${ZIGLANG_VERSION}"
  fi
  if [ ! -x "$tools/bin/cargo-zigbuild" ] || [ "$(cat "$tools/zigbuild.version" 2>/dev/null)" != "$CARGO_ZIGBUILD_VERSION" ]; then
    cargo install --locked --quiet --root "$tools" --version "$CARGO_ZIGBUILD_VERSION" cargo-zigbuild
    printf '%s' "$CARGO_ZIGBUILD_VERSION" > "$tools/zigbuild.version"
  fi
  export PATH="$tools/py/ziglang:$tools/bin:$PATH"
  rustup target add "$target" >/dev/null 2>&1 || true
  cargo zigbuild --release --locked -p ras-commander-fast-precompute-cli --target "${target}.${GLIBC_FLOOR}"
  # cargo-zigbuild writes to <target dir>/<triple>/release, without the glibc suffix.
else
  cargo build --release --locked -p ras-commander-fast-precompute-cli --target "$target"
fi
name="fast-precompute-${label}-${platform}"
rm -rf "dist/$name"
mkdir -p "dist/$name"
for exe in fast-precompute fast-precompute-hdf-writer; do
  cp "${target_dir}/${target}/release/${exe}${suffix}" "dist/$name/"
done
cp LICENSE THIRD_PARTY_NOTICES.md README.md CHANGELOG.md "dist/$name/"
cp -r docs "dist/$name/docs"
"dist/$name/fast-precompute${suffix}" --version
cd dist
if [ "${RUNNER_OS:-}" = "Windows" ] || [ -n "$suffix" ]; then
  python -c "import shutil, sys; shutil.make_archive(sys.argv[1], 'zip', '.', sys.argv[1])" "$name"
else
  tar -czf "$name.tar.gz" "$name"
fi
rm -rf "$name"
