"""Replay the equivalence rows against the binaries of a draft release.

The rows are listed in harness/replay_rows.json. Each names an abstract native-reference
location id; the folder behind an id exists only on the host that holds the native HEC-RAS
references, and the id-to-folder map is passed with --locations (a JSON object, kept outside this
repository). The binaries come from a downloaded draft release (--assets, checked against
SHA256SUMS with --sums-sha256) or from explicit --binary and --writer paths.

For every selected row the driver
1. checks that the location exists and that each native output matches the SHA-256 in the row
   (a row whose location is missing is reported as `unlocated`, never as a pass);
2. stages a copy of the project inputs beside --out (native outputs are not copied; modification
   times are kept; the location is never written);
3. runs `fast-precompute build` and then harness/compare_bundle.py's comparison against the
   native folder.

Row statuses: equivalent, different, refused, error, native-mismatch, input-mismatch, unlocated.
Each row states what it expects (`expected`: equivalent, equivalent-under-allowlist or refused; a
refused row may also name the refusal key it expects). Exit 0 only when every selected row did what
it expected; 1 when a selected row ran and did not (different, an unexpected refusal or key, an
error, a hash mismatch) or was unlocated while others ran; 2 on a usage or input error; 3 when no
selected row could run (all unlocated).

Build arguments may use {ledger} (the --ledger file) and {native} (the row's native-reference
folder, used by the one-core routes that take a captured geometry HDF as --geometry-refresh).
A row may carry `input_sha256` ({file name: SHA-256}, checked on the staged inputs) and
`allow_if_input_sha256` (the row's `allow` pairs apply only while the staged inputs have those
hashes; any other input is compared with the default allowlist alone).

Requires h5py and numpy for the comparison. Linux and Windows. The driver never runs HEC-RAS.
"""

from argparse import ArgumentParser
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import time
import zipfile

HERE = Path(__file__).resolve().parent
DEFAULT_ROWS = HERE / "replay_rows.json"
ID_PATTERN = re.compile(r"^[a-z0-9][a-z0-9._-]*(/[a-z0-9][a-z0-9._-]*)+$")


class ReplayError(Exception):
    pass


def sha256_file(path: Path) -> str:
    digest = sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def load_rows(path: Path) -> list[dict]:
    document = json.loads(path.read_text(encoding="utf-8"))
    rows = document["rows"]
    seen = set()
    for row in rows:
        for key in ("id", "kind", "plan_file", "stem", "plan", "native_location"):
            if key not in row:
                raise ReplayError(f"row {row.get('id', '?')} lacks '{key}'")
        if row["id"] in seen:
            raise ReplayError(f"duplicate row id {row['id']}")
        seen.add(row["id"])
        for key in ("id", "native_location", "input_location"):
            if key in row and not ID_PATTERN.match(row[key]):
                raise ReplayError(f"row {row['id']}: '{key}' is not an abstract id: {row[key]!r}")
    return rows


def check_staged_hashes(staged: Path, expected: dict) -> list[str]:
    """Problems with the staged inputs: a named file is missing or hashes differently."""
    problems = []
    for name, digest in sorted(expected.items()):
        path = staged / name
        if not path.is_file():
            problems.append(f"{name} is missing from the inputs")
        elif sha256_file(path) != digest:
            problems.append(f"{name} hashes to {sha256_file(path)}, the row says {digest}")
    return problems


def row_allowlist(row: dict, staged: Path) -> tuple:
    """The row's extra (object, attribute) exceptions that apply to the staged inputs.

    Without `allow_if_input_sha256` the row's `allow` list always applies. With it, the list
    applies only when every named staged file has the stated SHA-256, so an exception granted
    for one input cache is never applied to another.
    """
    pairs = tuple(tuple(pair) for pair in row.get("allow", []))
    scope = row.get("allow_if_input_sha256")
    if pairs and scope and check_staged_hashes(staged, scope):
        return ()
    return pairs


def meets_expectation(row: dict, result: dict) -> bool:
    """True when the status (and, for a refusal, the key) is what the row says it expects."""
    expected = row.get("expected", "equivalent")
    status = result["status"]
    if expected == "refused":
        key = row.get("expected_refusal_key")
        return status == "refused" and (key is None or result.get("refusal_key") == key)
    return status == "equivalent"


def select_rows(rows: list[dict], only: list[str]) -> list[dict]:
    """Keep the rows whose id matches any --only pattern (regular expression, full match on the
    id or on a leading path segment such as 'stock-702'); keep all when none is given."""
    if not only:
        return list(rows)
    patterns = [re.compile(item) for item in only]
    chosen = [row for row in rows if any(p.fullmatch(row["id"]) or p.fullmatch(row["id"].split("/")[0])
                                         for p in patterns)]
    if not chosen:
        raise ReplayError("no row matches --only")
    return chosen


def render_args(args: list[str], values: dict) -> list[str]:
    out = []
    for arg in args:
        for key, value in values.items():
            arg = arg.replace("{" + key + "}", str(value))
        if "{" in arg:
            raise ReplayError(f"unresolved placeholder in {arg!r}")
        out.append(arg)
    return out


def verify_native(folder: Path, expected: dict) -> list[str]:
    """Return the problems with the native outputs: a missing file or a different SHA-256."""
    problems = []
    for name, digest in sorted(expected.items()):
        path = folder / name
        if not path.is_file():
            problems.append(f"{name} is missing")
        elif sha256_file(path) != digest:
            problems.append(f"{name} hashes to {sha256_file(path)}, the row says {digest}")
    return problems


def stage_inputs(source: Path, destination: Path, exclude: set[str]) -> int:
    """Copy `source` to `destination`, skipping the named files and keeping modification times."""
    count = 0
    for path in sorted(source.rglob("*")):
        relative = path.relative_to(source)
        if relative.as_posix() in exclude:
            continue
        target = destination / relative
        if path.is_dir():
            target.mkdir(parents=True, exist_ok=True)
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(path, target)
            count += 1
    return count


def native_geometry(folder: Path, stem: str) -> str:
    sidecars = sorted(p.name for p in folder.iterdir() if re.fullmatch(re.escape(stem) + r"\.x\d\d", p.name))
    if len(sidecars) != 1:
        raise ReplayError(f"expected exactly one {stem}.xGG in the native folder, found {sidecars}")
    return sidecars[0][-2:]


def run_row(row: dict, locations: dict, binary: Path, writer: Path, out: Path, extra: dict) -> dict:
    result = {"id": row["id"], "kind": row["kind"], "plan_file": row["plan_file"],
              "expected": row.get("expected", "equivalent")}
    started = time.monotonic()
    native_id = row["native_location"]
    input_id = row.get("input_location", native_id)
    missing = [i for i in (native_id, input_id) if i not in locations or not Path(locations[i]).is_dir()]
    if missing:
        result["status"] = "unlocated"
        result["detail"] = "no folder for " + ", ".join(sorted(set(missing)))
        return result
    native = Path(locations[native_id])
    inputs = Path(locations[input_id])
    problems = verify_native(native, row.get("native_outputs", {}))
    if problems:
        result.update(status="native-mismatch", detail="; ".join(problems))
        return result
    work = out / "rows" / row["id"]
    if work.exists():
        raise ReplayError(f"{work} already exists; --out must be a new folder")
    staged = work / "input"
    produced = work / "bundle"
    staged.mkdir(parents=True)
    exclude = set(row.get("exclude_from_input", row.get("native_outputs", {}).keys()))
    result["input_files"] = stage_inputs(inputs, staged, exclude)
    mismatched = check_staged_hashes(staged, row.get("input_sha256", {}))
    if mismatched:
        result.update(status="input-mismatch", detail="; ".join(mismatched), as_expected=False)
        return result
    args = render_args(row.get("build_args", ["--host-processors", "8"]), {**extra, "native": native})
    report = work / "build-report.json"
    command = [str(binary), "build", str(staged / row["plan_file"]), "--out", str(produced),
               "--writer", str(writer), "--report", str(report), *args]
    process = subprocess.run(command, capture_output=True, text=True)
    (work / "build.stdout.txt").write_text(process.stdout[-20000:], encoding="utf-8")
    (work / "build.stderr.txt").write_text(process.stderr[-20000:], encoding="utf-8")
    result["build_exit"] = process.returncode
    if process.returncode == 3:
        result["status"] = "refused"
        lines = [line for line in process.stderr.strip().splitlines() if "GLIBC_" not in line]
        result["detail"] = (lines or [""])[0][:300]
        try:
            features = json.loads(report.read_text(encoding="utf-8")).get("features") or [{}]
            result["refusal_key"] = features[0].get("key")
        except (OSError, ValueError, AttributeError):
            pass
    elif process.returncode != 0:
        result["status"] = "error"
        result["detail"] = (process.stderr.strip().splitlines() or [""])[0][:300]
    else:
        sys.path.insert(0, str(HERE))
        import compare_bundle
        applied = row_allowlist(row, staged)
        allow = compare_bundle.DEFAULT_ALLOWLIST + applied
        geometry = row.get("geometry") or native_geometry(native, row["stem"])
        source = "native"
        try:
            source = json.loads(report.read_text(encoding="utf-8")).get("geometry_source") or "native"
        except (OSError, ValueError, AttributeError):
            pass
        comparison = compare_bundle.compare(native, produced, row["stem"], row["plan"], geometry, allow,
                                            geometry_source=source)
        (work / "compare.json").write_text(json.dumps(comparison, indent=2, allow_nan=False) + "\n",
                                           encoding="utf-8")
        result["status"] = "equivalent" if comparison["equivalent"] else "different"
        result["container_only"] = comparison.get("container_only", [])
        result["geometry_source"] = source
        result["scoped_exceptions"] = [list(pair) for pair in applied]
        result["scoped_exceptions_skipped"] = bool(row.get("allow")) and not applied
        result["scoped_allowlist_used"] = comparison.get("scoped_allowlist_used", [])
    result["as_expected"] = meets_expectation(row, result)
    result["seconds"] = round(time.monotonic() - started, 1)
    return result


def summarize(results: list[dict]) -> dict:
    counts: dict = {}
    for result in results:
        counts[result["status"]] = counts.get(result["status"], 0) + 1
    unexpected = [r.get("id", "?") for r in results if r["status"] != "unlocated"
                  and not r.get("as_expected", r["status"] == "equivalent")]
    if unexpected:
        code = 1
    elif results and all(r["status"] == "unlocated" for r in results):
        code = 3
    elif any(r["status"] == "unlocated" for r in results):
        code = 1
    else:
        code = 0
    return {"counts": counts, "total": len(results), "unexpected": unexpected, "exit": code}


def binaries_from_assets(assets: Path, sums_sha256: str, work: Path) -> tuple[Path, Path, dict]:
    """Verify the downloaded draft assets and unpack this platform's command-line archive."""
    sys.path.insert(0, str(HERE.parent / "scripts"))
    import release_tool
    listed = release_tool.verify(assets, sums_sha256)
    windows = sys.platform == "win32"
    wanted = ".zip" if windows else ".tar.gz"
    platform_tag = "windows" if windows else "linux"
    archives = [n for n in sorted(listed) if n.endswith(wanted) and platform_tag in n.lower()
                and not n.endswith(".whl")]
    if len(archives) != 1:
        raise ReplayError(f"expected one {platform_tag} command-line archive in the assets, found {archives}")
    target = work / "release-binaries"
    target.mkdir(parents=True)
    archive = assets / archives[0]
    if windows:
        with zipfile.ZipFile(archive) as bundle:
            bundle.extractall(target)
    else:
        with tarfile.open(archive) as bundle:
            for member in bundle.getmembers():
                name = Path(member.name)
                if name.is_absolute() or ".." in name.parts or not (member.isfile() or member.isdir()):
                    raise ReplayError(f"{archives[0]} holds an unsafe member: {member.name}")
            bundle.extractall(target)
    suffix = ".exe" if windows else ""
    found = {p.name: p for p in target.rglob("*") if p.is_file()}
    try:
        binary, writer = found["fast-precompute" + suffix], found["fast-precompute-hdf-writer" + suffix]
    except KeyError as error:
        raise ReplayError(f"{archives[0]} does not contain {error}") from None
    for path in (binary, writer):
        path.chmod(path.stat().st_mode | 0o111)
    return binary, writer, {"archive": archives[0], "archive_sha256": listed[archives[0]],
                            "binary_sha256": sha256_file(binary), "writer_sha256": sha256_file(writer)}


def main() -> int:
    parser = ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--rows", type=Path, default=DEFAULT_ROWS)
    parser.add_argument("--locations", type=Path, help="JSON object mapping location ids to folders")
    parser.add_argument("--assets", type=Path, help="downloaded draft assets (with SHA256SUMS)")
    parser.add_argument("--sums-sha256", help="expected SHA-256 of SHA256SUMS (required with --assets)")
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--writer", type=Path)
    parser.add_argument("--ledger", type=Path, help="frozen-geometry ledger, used by rows that name {ledger}")
    parser.add_argument("--only", action="append", default=[], metavar="REGEX")
    parser.add_argument("--jobs", type=int, default=1)
    parser.add_argument("--list", action="store_true", help="print the selected row ids and exit")
    parser.add_argument("--out", type=Path, required=True, help="new folder for staged inputs, bundles and reports")
    args = parser.parse_args()
    try:
        rows = select_rows(load_rows(args.rows), args.only)
        if args.list:
            print("\n".join(row["id"] for row in rows))
            return 0
        if args.out.exists():
            raise ReplayError(f"{args.out} exists; --out must be a new folder")
        locations = json.loads(args.locations.read_text(encoding="utf-8")) if args.locations else {}
        args.out.mkdir(parents=True)
        provenance: dict = {}
        if args.assets:
            if not args.sums_sha256:
                raise ReplayError("--assets needs --sums-sha256")
            binary, writer, provenance = binaries_from_assets(args.assets, args.sums_sha256, args.out)
        elif args.binary and args.writer:
            binary, writer = args.binary.resolve(), args.writer.resolve()
            provenance = {"binary_sha256": sha256_file(binary), "writer_sha256": sha256_file(writer)}
        else:
            raise ReplayError("give --assets with --sums-sha256, or --binary and --writer")
        extra = {}
        if args.ledger:
            extra["ledger"] = args.ledger.resolve()
            provenance["ledger_sha256"] = sha256_file(args.ledger)
        if any("{ledger}" in " ".join(r.get("build_args", [])) for r in rows) and "ledger" not in extra:
            print("replay_rows: rows that name {ledger} will report an error without --ledger",
                  file=sys.stderr)
    except (ReplayError, OSError, json.JSONDecodeError) as error:
        print(f"replay_rows: {error}", file=sys.stderr)
        return 2

    def one(row: dict) -> dict:
        try:
            return run_row(row, locations, binary, writer, args.out, extra)
        except (ReplayError, OSError) as error:
            return {"id": row["id"], "kind": row["kind"], "status": "error", "detail": str(error)}

    with ThreadPoolExecutor(max_workers=max(1, args.jobs)) as pool:
        results = list(pool.map(one, rows))
    summary = summarize(results)
    document = {"provenance": provenance, "platform": sys.platform, "rows_file": args.rows.name,
                "summary": summary, "results": results}
    (args.out / "replay-summary.json").write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
    for result in results:
        print(f"{result['status']:15} {result['id']}  {result.get('detail', '')}"[:200])
    print(json.dumps(summary))
    return summary["exit"]


if __name__ == "__main__":
    sys.exit(main())
