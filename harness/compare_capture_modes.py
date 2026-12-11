"""Compare two native pre-solve bundles captured with different RasPreprocess stop modes.

This is the poll-versus-solver_create mode-equivalence gate. Both bundles are native HEC-RAS
handoffs captured from byte-identical inputs: one stopped by polling (`pre_solve_stop="poll"`),
the other at solver creation (`pre_solve_stop="solver_create"`). The gate runs the unchanged
`compare_bundle.compare` with `DEFAULT_ALLOWLIST`, then applies one extra, named exclusion:
`CAPTURE_MODE_WALLCLOCK_ATTRS`.

`CAPTURE_MODE_WALLCLOCK_ATTRS` covers only the per-area `Data Date` and
`Property Tables Last Computed` attributes on `/Geometry/2D Flow Areas/<area>`. HEC-RAS stamps
both with the wall-clock time during 2D preprocessing, so two separate native runs from the same
stock geometry differ by their launch gap. A difference is excluded only when both values parse
as HEC-RAS timestamps and each one falls inside its own run's launch/finish window. Anything
else, including a different attribute, a non-area object, a dtype or presence difference, or a
timestamp outside its window, remains a failure.

Scope: this exclusion applies only to the capture-mode gate. It does not change
`DEFAULT_ALLOWLIST` and it does not apply to fast-precompute admission, where `Data Date` stays
significant. See gpt-cmdr/ras-commander#985.

HEC-RAS writes these timestamps in the capture host's local time at one-second resolution. The
caller supplies each run's UTC launch and finish times and the host's UTC offset for that run.

Exit 0 when equivalent, 1 when not, 2 on a usage or input error. Requires h5py and numpy.
"""

from argparse import ArgumentParser
import copy
from datetime import datetime, timedelta, timezone
import json
from pathlib import Path, PurePosixPath
import re
import sys

import h5py
import numpy as np

from compare_bundle import DEFAULT_ALLOWLIST, compare

GATE = "capture-mode-equivalence"
SCHEMA = "fast-precompute-capture-mode/v1"
AREA_PARENT = "/Geometry/2D Flow Areas"
CAPTURE_MODE_WALLCLOCK_ATTRS = ("Data Date", "Property Tables Last Computed")

# compare_hdf sets "equivalent" from exactly these keys.
_HDF_EQUIVALENCE_KEYS = (
    "native_only", "rust_only", "link_differences", "structure_differences",
    "attribute_differences", "payload_differences", "unsupported",
)
_STAMP = re.compile(r"(\d{2})([A-Za-z]{3})(\d{4}) (\d{2}):(\d{2}):(\d{2})")
_MONTHS = {name: index for index, name in enumerate(
    ("JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"), 1)}


class RunWindow:
    """One native run's UTC launch/finish window and the host UTC offset for that run."""

    def __init__(self, started_utc: datetime, finished_utc: datetime, utc_offset_minutes: int):
        for value in (started_utc, finished_utc):
            if value.tzinfo is None:
                raise ValueError("run window times must be timezone-aware")
        if finished_utc < started_utc:
            raise ValueError("run window finishes before it starts")
        if not -14 * 60 <= utc_offset_minutes <= 14 * 60:
            raise ValueError(f"implausible UTC offset: {utc_offset_minutes} minutes")
        # HEC-RAS truncates to whole seconds, so the earliest valid stamp is the launch second.
        self.start = started_utc.astimezone(timezone.utc).replace(microsecond=0)
        self.finish = finished_utc.astimezone(timezone.utc)
        self.offset = timedelta(minutes=utc_offset_minutes)

    def as_dict(self) -> dict:
        return {"started_utc": self.start.isoformat(), "finished_utc": self.finish.isoformat(),
                "utc_offset_minutes": int(self.offset.total_seconds() // 60)}


def parse_stamp(value) -> datetime:
    """Parse an HEC-RAS `ddMonYYYY HH:MM:SS` stamp (month in any case) as naive local time."""
    if isinstance(value, bytes):
        value = value.decode("ascii")
    if not isinstance(value, str):
        raise ValueError(f"timestamp is not a string: {value!r}")
    match = _STAMP.fullmatch(value.strip())
    if not match:
        raise ValueError(f"not an HEC-RAS timestamp: {value!r}")
    day, month, year, hour, minute, second = match.groups()
    if month.upper() not in _MONTHS:
        raise ValueError(f"unknown month in timestamp: {value!r}")
    return datetime(int(year), _MONTHS[month.upper()], int(day), int(hour), int(minute), int(second))


def _scalar(value):
    if isinstance(value, np.ndarray):
        if value.size != 1:
            raise ValueError(f"timestamp attribute is not scalar: shape {value.shape}")
        value = value.reshape(-1)[0]
    if isinstance(value, np.bytes_):
        value = bytes(value)
    elif isinstance(value, np.str_):
        value = str(value)
    return value


def _check_stamp(handle, obj: str, attribute: str, window: RunWindow) -> dict:
    node = handle.get(obj)
    if not isinstance(node, h5py.Group) or attribute not in node.attrs:
        raise ValueError(f"{obj}:{attribute} is not a group attribute")
    raw = _scalar(node.attrs[attribute])
    local = parse_stamp(raw)
    stamp = (local - window.offset).replace(tzinfo=timezone.utc)
    inside = window.start <= stamp <= window.finish
    text = raw.decode("ascii") if isinstance(raw, bytes) else str(raw)
    return {"value": text, "utc": stamp.isoformat(), "inside_window": inside}


def _excludable(entry, poll_hdf, solver_hdf, poll: RunWindow, solver: RunWindow):
    obj, attribute = entry["attribute"]
    parent = str(PurePosixPath(obj).parent)
    if parent != AREA_PARENT or attribute not in CAPTURE_MODE_WALLCLOCK_ATTRS:
        return None
    if entry.get("reason") != "value":
        return None
    try:
        a = _check_stamp(poll_hdf, obj, attribute, poll)
        b = _check_stamp(solver_hdf, obj, attribute, solver)
    except ValueError as error:
        return {"attribute": [obj, attribute], "excluded": False, "error": str(error)}
    return {"attribute": [obj, attribute], "excluded": a["inside_window"] and b["inside_window"],
            "poll": a, "solver_create": b}


def compare_modes(poll: Path, solver: Path, name: str, plan: str, geometry: str,
                  poll_window: RunWindow, solver_window: RunWindow) -> dict:
    """Run the unchanged bundle comparison, then apply only the capture-mode wall-clock exclusion."""
    base = compare(poll, solver, name, plan, geometry, DEFAULT_ALLOWLIST)
    report = copy.deepcopy(base)
    hdf_report = report["hdf"]
    if hdf_report["equivalent"] != (not any(hdf_report[key] for key in _HDF_EQUIVALENCE_KEYS)):
        raise ValueError("hdf_compare equivalence keys changed; update compare_capture_modes")
    excluded, rejected, remaining = [], [], []
    hdf = f"{name}.p{plan}.tmp.hdf"
    with h5py.File(poll / hdf, "r") as a, h5py.File(solver / hdf, "r") as b:
        for entry in hdf_report["attribute_differences"]:
            decision = _excludable(entry, a, b, poll_window, solver_window)
            if decision is None:
                remaining.append(entry)
            elif decision["excluded"]:
                excluded.append(decision)
            else:
                rejected.append(decision)
                remaining.append(entry)
    hdf_report["attribute_differences"] = remaining
    hdf_report["capture_mode_wallclock_exclusions"] = excluded
    hdf_report["capture_mode_wallclock_rejections"] = rejected
    hdf_report["equivalent"] = not any(hdf_report[key] for key in _HDF_EQUIVALENCE_KEYS)
    report["equivalent"] = (hdf_report["equivalent"]
                            and all(s["equivalent"] for s in report["sidecars"].values())
                            and all(e["equivalent"] for e in report["external_inputs"].values()))
    report["schema"] = SCHEMA
    report["gate"] = GATE
    report["base_schema"] = base["schema"]
    report["base_equivalent"] = base["equivalent"]
    report["capture_mode_wallclock_attrs"] = {"object_parent": AREA_PARENT,
                                              "attributes": list(CAPTURE_MODE_WALLCLOCK_ATTRS)}
    report["run_windows"] = {"poll": poll_window.as_dict(), "solver_create": solver_window.as_dict()}
    return report


def _utc(text: str) -> datetime:
    value = datetime.fromisoformat(text.replace("Z", "+00:00"))
    if value.tzinfo is None:
        raise ValueError(f"time must include a UTC offset: {text!r}")
    return value


def main() -> int:
    parser = ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("poll", type=Path, help="native pre-solve folder captured with pre_solve_stop='poll'")
    parser.add_argument("solver_create", type=Path,
                        help="native pre-solve folder captured with pre_solve_stop='solver_create'")
    parser.add_argument("name", help="project basename, for example BaldEagleDamBrk")
    parser.add_argument("plan", help="plan number, for example 03")
    parser.add_argument("geometry", help="geometry number of the execution sidecar, for example 09")
    for mode in ("poll", "solver"):
        parser.add_argument(f"--{mode}-window", nargs=2, required=True, metavar=("STARTED_UTC", "FINISHED_UTC"),
                            help=f"{mode} run launch and finish times, ISO 8601 with offset")
        parser.add_argument(f"--{mode}-utc-offset", type=int, required=True, metavar="MINUTES",
                            help=f"capture host UTC offset during the {mode} run, for example -300")
    parser.add_argument("--report", type=Path, help="write the JSON report here (new file)")
    args = parser.parse_args()
    try:
        poll_window = RunWindow(*map(_utc, args.poll_window), args.poll_utc_offset)
        solver_window = RunWindow(*map(_utc, args.solver_window), args.solver_utc_offset)
        report = compare_modes(args.poll, args.solver_create, args.name, f"{int(args.plan):02d}",
                               f"{int(args.geometry):02d}", poll_window, solver_window)
    except (OSError, ValueError) as error:
        print(f"compare_capture_modes: {error}", file=sys.stderr)
        return 2
    text = json.dumps(report, indent=2, allow_nan=False)
    if args.report:
        with args.report.open("x", encoding="utf-8") as stream:
            stream.write(text + "\n")
    print(text)
    return 0 if report["equivalent"] else 1


if __name__ == "__main__":
    sys.exit(main())
