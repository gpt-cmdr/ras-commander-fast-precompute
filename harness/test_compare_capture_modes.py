"""Tests for the poll-versus-solver_create capture-mode wall-clock exclusion."""

from datetime import datetime, timezone
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory
import unittest

import h5py

from compare_bundle import DEFAULT_ALLOWLIST, compare
from compare_capture_modes import CAPTURE_MODE_WALLCLOCK_ATTRS, RunWindow, compare_modes, parse_stamp

NAME, PLAN, GEOM = "BaldEagleDamBrk", "03", "09"
HDF = f"{NAME}.p{PLAN}.tmp.hdf"
AREA = "/Geometry/2D Flow Areas/BaldEagleCr"
OFFSET = -300  # host local time is UTC-05:00
POLL = RunWindow(datetime(2026, 12, 7, 22, 35, 36, 402017, tzinfo=timezone.utc),
                 datetime(2026, 12, 7, 22, 35, 59, 118381, tzinfo=timezone.utc), OFFSET)
SOLVER = RunWindow(datetime(2026, 12, 7, 22, 36, 55, 714453, tzinfo=timezone.utc),
                   datetime(2026, 12, 7, 22, 37, 23, 978336, tzinfo=timezone.utc), OFFSET)


def bundle(folder: Path, data_date: str, tables: str, **extra):
    folder.mkdir()
    with h5py.File(folder / HDF, "w") as hdf:
        hdf.create_group("Event Conditions").attrs["Completed Successfully"] = "True"
        area = hdf.require_group(AREA)
        # HEC-RAS writes fixed-length byte strings; h5py reads them back as numpy.bytes_.
        area.attrs.create("Data Date", data_date.encode(), dtype=f"S{len(data_date)}")
        area.attrs.create("Property Tables Last Computed", tables.encode(), dtype=f"S{len(tables)}")
        area["Cells Center Coordinate"] = [[0.0, 0.0], [1.0, 1.0]]
        geometry = hdf["/Geometry"]
        geometry.attrs["Data Date"] = extra.get("geometry_date", "10Apr2019 14:18:36").encode()
        area.attrs["Cell Count"] = extra.get("cell_count", 2)
    for sidecar in (f"{NAME}.b{PLAN}", f"{NAME}.x{GEOM}"):
        (folder / sidecar).write_bytes(b"sidecar")


class CaptureModeGate(unittest.TestCase):
    def run_pair(self, poll_kwargs, solver_kwargs):
        with TemporaryDirectory() as scratch:
            poll, solver = Path(scratch) / "poll", Path(scratch) / "solver"
            bundle(poll, **poll_kwargs)
            bundle(solver, **solver_kwargs)
            base = compare(poll, solver, NAME, PLAN, GEOM, DEFAULT_ALLOWLIST)
            return base, compare_modes(poll, solver, NAME, PLAN, GEOM, POLL, SOLVER)

    def test_be03_timestamps_inside_windows_are_excluded(self):
        base, report = self.run_pair(
            {"data_date": "07Dec2026 17:35:39", "tables": "07DEC2026 17:35:57"},
            {"data_date": "07Dec2026 17:36:59", "tables": "07DEC2026 17:37:19"})
        self.assertFalse(base["equivalent"], "DEFAULT_ALLOWLIST must not cover the area stamps")
        self.assertTrue(report["equivalent"])
        self.assertEqual(report["allowlist"], [list(pair) for pair in DEFAULT_ALLOWLIST])
        excluded = {tuple(item["attribute"]) for item in report["hdf"]["capture_mode_wallclock_exclusions"]}
        self.assertEqual(excluded, {(AREA, name) for name in CAPTURE_MODE_WALLCLOCK_ATTRS})

    def test_stamp_outside_its_own_window_fails(self):
        # Solver Data Date falls in the poll window, not its own.
        _, report = self.run_pair(
            {"data_date": "07Dec2026 17:35:39", "tables": "07DEC2026 17:35:57"},
            {"data_date": "07Dec2026 17:35:40", "tables": "07DEC2026 17:37:19"})
        self.assertFalse(report["equivalent"])
        rejected = report["hdf"]["capture_mode_wallclock_rejections"]
        self.assertEqual([item["attribute"] for item in rejected], [[AREA, "Data Date"]])

    def test_stock_date_against_run_date_fails(self):
        _, report = self.run_pair(
            {"data_date": "10Apr2019 14:18:36", "tables": "07DEC2026 17:35:57"},
            {"data_date": "07Dec2026 17:36:59", "tables": "07DEC2026 17:37:19"})
        self.assertFalse(report["equivalent"])

    def test_unparseable_stamp_fails(self):
        _, report = self.run_pair(
            # Same length as a real stamp, so the comparator reports a value difference.
            {"data_date": "07Dec2026 17:35:39", "tables": "07DEC2026 17:3X:57"},
            {"data_date": "07Dec2026 17:36:59", "tables": "07DEC2026 17:37:19"})
        self.assertFalse(report["equivalent"])
        self.assertIn("error", report["hdf"]["capture_mode_wallclock_rejections"][0])

    def test_other_area_attribute_still_fails(self):
        _, report = self.run_pair(
            {"data_date": "07Dec2026 17:35:39", "tables": "07DEC2026 17:35:57"},
            {"data_date": "07Dec2026 17:36:59", "tables": "07DEC2026 17:37:19", "cell_count": 3})
        self.assertFalse(report["equivalent"])
        self.assertEqual(report["hdf"]["attribute_differences"],
                         [{"attribute": [AREA, "Cell Count"], "reason": "value"}])

    def test_data_date_outside_area_parent_still_fails(self):
        _, report = self.run_pair(
            {"data_date": "07Dec2026 17:35:39", "tables": "07DEC2026 17:35:57",
             "geometry_date": "07Dec2026 17:35:39"},
            {"data_date": "07Dec2026 17:36:59", "tables": "07DEC2026 17:37:19",
             "geometry_date": "07Dec2026 17:36:59"})
        self.assertFalse(report["equivalent"])
        self.assertEqual(report["hdf"]["attribute_differences"],
                         [{"attribute": ["/Geometry", "Data Date"], "reason": "value"}])

    def test_parse_stamp_accepts_both_month_cases(self):
        self.assertEqual(parse_stamp("07DEC2026 17:37:19"), parse_stamp(b"07Dec2026 17:37:19"))
        with self.assertRaises(ValueError):
            parse_stamp("2026-12-07 17:37:19")


if __name__ == "__main__":
    unittest.main()
