"""Compare a fast-precompute bundle with a native HEC-RAS pre-solve bundle.

The native bundle is the folder where HEC-RAS stopped at the pre-solve handoff: it holds
<name>.pNN.tmp.hdf, <name>.bNN and <name>.xGG (GG is the geometry number). The candidate is a
`fast-precompute build` output folder.

Checks, in order:
1. Both HDFs are pre-solve handoffs: no Results group and Event Conditions completed.
2. The HDFs compare by object inventory, links, datatype, shape, storage layout, attributes and
   payload (harness/hdf_compare.py). Only the exact (object path, attribute) pairs in the
   allowlist may differ; see docs/validation.md#volatile-attributes.
3. Both sidecars compare by SHA-256 (exact bytes, no newline normalization).
4. Every other file the candidate bundle carries or its build receipt names (for example a DSS
   input) compares by SHA-256 against the same relative path in the native folder.

A geometry HDF written by fast-preprocess adds one scoped, conditional exception (step 2): the four
per-area stamp attributes in SCOPED_FAST_PREPROCESS_ATTRIBUTES, on the direct child groups of
/Geometry/2D Flow Areas of the plan HDF, and only when the build report passed with --build-report
says geometry_source is "fast-preprocess". A native-sourced build never gets them. Payloads stay
bitwise, and the attributes must be present with the same datatype and shape; only their values may
differ.

Exit 0 when equivalent, 1 when not, 2 on a usage or input error. Requires h5py and numpy.
"""

from argparse import ArgumentParser
from hashlib import sha256
import json
from pathlib import Path, PurePosixPath
import sys

import h5py

from hdf_compare import compare_hdf

# The three attributes HEC-RAS stamps with the processing time or the staging location.
DEFAULT_ALLOWLIST = (
    ("/Geometry", "Geometry Time"),
    ("/Event Conditions", "Date Processed"),
    ("/Plan Data/Plan Information", "Project Filename"),
)


# The per-area stamps a fast-preprocess geometry HDF carries (the source-file times), which the
# plan HDF copies from the geometry cache it was built from. Allowed only under the 2D area groups
# and only for a build the report marks geometry_source "fast-preprocess".
SCOPED_FAST_PREPROCESS_ATTRIBUTES = (
    "Land Cover Date Last Modified",
    "Land Cover File Date",
    "Property Tables Last Computed",
    "Terrain File Date",
)
AREAS = "/Geometry/2D Flow Areas"
GEOMETRY_SOURCES = ("native", "fast-preprocess")


def scoped_allowlist(geometry_source: str, *files: Path) -> tuple:
    """The conditional (object path, attribute) pairs for one build; empty unless fast-preprocess."""
    if geometry_source not in GEOMETRY_SOURCES:
        raise ValueError(f"geometry_source must be one of {GEOMETRY_SOURCES}, got {geometry_source!r}")
    if geometry_source != "fast-preprocess":
        return ()
    areas = set()
    for path in files:
        with h5py.File(path, "r") as handle:
            group = handle.get(AREAS)
            if isinstance(group, h5py.Group):
                areas.update(name for name in group if group.get(name, getclass=True) is h5py.Group)
    return tuple((f"{AREAS}/{area}", name) for area in sorted(areas)
                 for name in SCOPED_FAST_PREPROCESS_ATTRIBUTES)


def artifact(path: Path) -> dict:
    digest = sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            digest.update(block)
    return {"path": str(path), "sha256": digest.hexdigest(), "bytes": path.stat().st_size}


# compare_hdf keys that are not part of its "equivalent" flag but still describe stored content.
_CONTAINER_ONLY_EXTRA_KEYS = ("type_encoding_differences", "storage_differences")


def is_hdf5(path: Path) -> bool:
    try:
        return bool(h5py.is_hdf5(path))
    except OSError:
        return False


def container_only(native: Path, rust: Path) -> dict | None:
    """Compare two byte-different HDF5 files as HDF with no allowlist.

    Returns None when either file is not HDF5. Otherwise returns an audit summary whose
    "equivalent" flag is true only when nothing beyond the container bytes differs.
    """
    if not (is_hdf5(native) and is_hdf5(rust)):
        return None
    try:
        report = compare_hdf(native, rust, ignored_attributes=())
    except (OSError, ValueError) as error:
        return {"equivalent": False, "error": str(error)}
    clean = report["equivalent"] and not any(report[key] for key in _CONTAINER_ONLY_EXTRA_KEYS)
    return {"equivalent": clean, "dataset_count": report["dataset_count"],
            "ignored_attributes": [],
            "differences": {key: len(report[key]) for key in (
                "native_only", "rust_only", "link_differences", "structure_differences",
                "attribute_differences", "payload_differences", "unsupported",
                *_CONTAINER_ONLY_EXTRA_KEYS)}}


def check_handoff(path: Path) -> None:
    with h5py.File(path, "r") as handle:
        if "Results" in handle:
            raise ValueError(f"{path} has a Results group; expected a pre-solve HDF")
        conditions = handle.get("Event Conditions")
        value = None if conditions is None else conditions.attrs.get("Completed Successfully")
        if value not in (b"True", "True"):
            raise ValueError(f"{path}: Event Conditions did not complete")


def relative(value: str) -> str:
    path = PurePosixPath(value.replace("\\", "/"))
    if path.is_absolute() or ".." in path.parts or ":" in value or not path.parts:
        raise ValueError(f"expected a relative bundle path, got {value!r}")
    return path.as_posix()


def compare(native: Path, rust: Path, name: str, plan: str, geometry: str, allow,
            geometry_source: str = "native") -> dict:
    hdf = f"{name}.p{plan}.tmp.hdf"
    sidecars = (f"{name}.b{plan}", f"{name}.x{geometry}")
    for folder in (native, rust):
        for file in (hdf, *sidecars):
            if not (folder / file).is_file():
                raise FileNotFoundError(folder / file)
    check_handoff(native / hdf)
    check_handoff(rust / hdf)
    scoped = scoped_allowlist(geometry_source, native / hdf, rust / hdf)
    hdf_report = compare_hdf(native / hdf, rust / hdf, ignored_attributes=tuple(allow) + scoped)
    # A scoped attribute may differ in value only: a missing attribute or a changed datatype or
    # shape stays a difference.
    scoped_set = {tuple(pair) for pair in scoped}
    scoped_violations = [item for item in hdf_report["ignored_attribute_differences"]
                         if tuple(item["attribute"]) in scoped_set and item["reason"] != "value"]
    scoped_used = [item["attribute"] for item in hdf_report["ignored_attribute_differences"]
                   if tuple(item["attribute"]) in scoped_set and item["reason"] == "value"]
    sidecar_report = {}
    for file in sidecars:
        a, b = artifact(native / file), artifact(rust / file)
        sidecar_report[file] = {"native": a, "rust": b, "equivalent": a["sha256"] == b["sha256"]}
    reserved = {hdf, *sidecars, f"{name}.p{plan}", "build-receipt.json"}
    dependencies = {p.relative_to(rust).as_posix() for p in rust.rglob("*") if p.is_file()}
    receipt = rust / "build-receipt.json"
    if receipt.is_file():
        build = json.loads(receipt.read_text(encoding="utf-8"))
        dependencies.update(relative(item["path"]) for item in build.get("outputs", []))
    external = {}
    for rel in sorted(dependencies - reserved):
        a = artifact(native / rel) if (native / rel).is_file() else None
        b = artifact(rust / rel) if (rust / rel).is_file() else None
        entry = {"native": a, "rust": b,
                 "equivalent": a is not None and b is not None and a["sha256"] == b["sha256"]}
        if a is not None and b is not None and not entry["equivalent"]:
            content = container_only(native / rel, rust / rel)
            if content is not None:
                entry["hdf"] = content
                if content["equivalent"]:
                    entry["equivalent"] = True
                    entry["note"] = "container_only"
        external[rel] = entry
    return {
        "schema": "fast-precompute-parity/v1",
        "equivalent": hdf_report["equivalent"] and not scoped_violations
        and all(s["equivalent"] for s in sidecar_report.values())
        and all(e["equivalent"] for e in external.values()),
        "allowlist": [list(pair) for pair in allow],
        "geometry_source": geometry_source,
        "scoped_allowlist": [list(pair) for pair in scoped],
        "scoped_allowlist_used": scoped_used,
        "scoped_allowlist_violations": scoped_violations,
        "hdf": hdf_report,
        "sidecars": sidecar_report,
        "external_inputs": external,
        "container_only": [rel for rel, entry in external.items()
                           if entry.get("note") == "container_only"],
    }


def main() -> int:
    parser = ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("native", type=Path, help="native pre-solve folder")
    parser.add_argument("rust", type=Path, help="fast-precompute build folder")
    parser.add_argument("name", help="project basename, for example Muncie")
    parser.add_argument("plan", help="plan number, for example 03")
    parser.add_argument("geometry", help="geometry number of the execution sidecar, for example 04")
    parser.add_argument("--report", type=Path, help="write the JSON report here (new file)")
    parser.add_argument("--build-report", type=Path, help="the `fast-precompute build --report` JSON of "
                        "this candidate; geometry_source is read from it (default: native)")
    parser.add_argument("--allow", nargs=2, action="append", default=[], metavar=("OBJECT", "ATTRIBUTE"),
                        help="add a scoped (object path, attribute) exception; record why in the evidence")
    args = parser.parse_args()
    allow = DEFAULT_ALLOWLIST + tuple(tuple(pair) for pair in args.allow)
    try:
        source = "native"
        if args.build_report is not None:
            build = json.loads(args.build_report.read_text(encoding="utf-8"))
            if build.get("verdict") != "written":
                raise ValueError(f"{args.build_report}: not a written build report")
            source = build.get("geometry_source")
        report = compare(args.native, args.rust, args.name, f"{int(args.plan):02d}",
                         f"{int(args.geometry):02d}", allow, source)
    except (OSError, ValueError) as error:
        print(f"compare_bundle: {error}", file=sys.stderr)
        return 2
    text = json.dumps(report, indent=2, allow_nan=False)
    if args.report:
        with args.report.open("x", encoding="utf-8") as stream:
            stream.write(text + "\n")
    print(text)
    if report["container_only"]:
        print("compare_bundle: container_only: bytes differ but HDF content is identical with no "
              "allowlist: " + ", ".join(report["container_only"]), file=sys.stderr)
    return 0 if report["equivalent"] else 1


if __name__ == "__main__":
    sys.exit(main())
