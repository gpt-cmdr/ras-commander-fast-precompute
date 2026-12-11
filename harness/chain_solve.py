"""Optional chained check: solve the Rust and the native pre-solve bundle with fast-unsteady.

Each case solves both bundles with the same `fast-unsteady` binary and compares the two
results with fast-unsteady's comparator (harness/compare.py in that repository). When a native
HEC-RAS result HDF of the same plan is given, each solved result is also compared with it.
A solver refusal is recorded with its log and no result.

manifest.json is a list of cases:
  {"slug": "muncie-p03", "rust": "<bundle dir>/Muncie.p03.tmp.hdf",
   "native": "<native dir>/Muncie.p03.tmp.hdf", "native_result": "<path or null>",
   "solve_args": ["--threads", "1"]}

Run serially; the solver settings (oneMKL, threads, Intel libm) are those of the fast-unsteady
build and environment, and are recorded in each solver report.
"""

from argparse import ArgumentParser
import json
from pathlib import Path
import subprocess
import sys


def run(command, log: Path) -> int:
    proc = subprocess.run([str(c) for c in command], capture_output=True, text=True, check=False)
    log.with_suffix(".stdout").write_text(proc.stdout, encoding="utf-8")
    log.with_suffix(".stderr").write_text(proc.stderr, encoding="utf-8")
    return proc.returncode


def main() -> int:
    parser = ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--fast-unsteady", type=Path, required=True, help="fast-unsteady executable")
    parser.add_argument("--compare", type=Path, required=True, help="fast-unsteady harness/compare.py")
    parser.add_argument("--out", type=Path, required=True, help="new receipt directory")
    args = parser.parse_args()
    cases = json.loads(args.manifest.read_text(encoding="utf-8"))
    args.out.mkdir()
    summary = {}
    for case in cases:
        work = args.out / case["slug"]
        work.mkdir()
        codes, results = {}, {}
        for side in ("rust", "native"):
            result = work / f"{side}.hdf"
            codes[f"{side}_solve"] = run(
                [args.fast_unsteady, "solve", case[side], "--out", result, *case.get("solve_args", [])],
                work / f"{side}-solve")
            results[side] = result if result.is_file() else None

        def compare(baseline, candidate, name):
            target = work / name
            target.mkdir()
            return run([sys.executable, args.compare, "--baseline", baseline, "--candidate", candidate,
                        "--out-dir", target], target / "compare")

        if results["rust"] and results["native"]:
            codes["rust_vs_native_bundle"] = compare(results["native"], results["rust"], "bundle-pair")
        native_result = case.get("native_result")
        if native_result and Path(native_result).is_file():
            for side in ("rust", "native"):
                if results[side]:
                    codes[f"{side}_vs_hec_result"] = compare(native_result, results[side], f"{side}-vs-hec")
        (work / "status.json").write_text(json.dumps(codes, indent=2), encoding="utf-8")
        summary[case["slug"]] = codes
        print(case["slug"], codes, flush=True)
    (args.out / "report.json").write_text(json.dumps(summary, indent=2), encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
