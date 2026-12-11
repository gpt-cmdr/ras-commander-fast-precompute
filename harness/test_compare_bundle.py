"""Regression tests for compare_bundle: link-only differences and container-only HDF inputs."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path
import shutil
from tempfile import TemporaryDirectory
import unittest
from unittest import mock

import h5py

from compare_bundle import AREAS, DEFAULT_ALLOWLIST, compare, main


TABLES = "/Geometry/Cross Sections/Property Tables"
ALIAS = "/Geometry/GeomPreprocess/Property Tables"
HDF = "BaldEagleDamBrk.p03.tmp.hdf"


class PropertyTablesLinks(unittest.TestCase):
    def test_alias_name_and_shared_target_are_significant(self):
        with TemporaryDirectory() as scratch:
            native = Path(scratch) / "native"
            rust = Path(scratch) / "rust"
            native.mkdir()
            with h5py.File(native / HDF, "w") as hdf:
                hdf.create_group("Event Conditions").attrs["Completed Successfully"] = "True"
                tables = hdf.create_group(TABLES)
                for index, name in enumerate(("Cell Info", "Cell Value", "XSEC Info", "XSEC Value")):
                    tables[name] = [index]
                hdf.require_group("/Geometry/GeomPreprocess")
                hdf[ALIAS] = tables
            for name in ("BaldEagleDamBrk.b03", "BaldEagleDamBrk.x09"):
                (native / name).write_bytes(b"sidecar")
            shutil.copytree(native, rust)

            def report():
                return compare(native, rust, "BaldEagleDamBrk", "03", "09", DEFAULT_ALLOWLIST)

            control = report()
            self.assertTrue(control["equivalent"])
            links = control["hdf"]["links"]["native"]
            self.assertEqual(links[ALIAS], ("hard", TABLES))
            self.assertEqual(links[TABLES], links[ALIAS])
            self.assertEqual(control["hdf"]["dataset_count"], 4)

            with h5py.File(rust / HDF, "r+") as hdf:
                del hdf[ALIAS]
            missing = report()
            self.assertFalse(missing["equivalent"])
            self.assertEqual(missing["hdf"]["native_only"], [ALIAS])
            self.assertEqual(missing["hdf"]["payload_differences"], {})

            with h5py.File(rust / HDF, "r+") as hdf:
                hdf.copy(TABLES, ALIAS)
            distinct = report()
            self.assertFalse(distinct["equivalent"])
            self.assertEqual(distinct["hdf"]["link_differences"], [
                {"path": ALIAS, "native": ("hard", TABLES), "rust": ("hard", ALIAS)},
            ])
            self.assertEqual(distinct["hdf"]["payload_differences"], {})


GEOMETRY = "Proj.g02.hdf"


def write_geometry(path: Path, *, order=("Alpha", "Beta"), libver="earliest", scratch_object=False,
                   payload=(1.0, 2.0, 3.0), stamp="2026-01-01 00:00:00"):
    """Write one synthetic geometry carrier. The arguments change only the container layout,
    except payload and stamp, which change stored content."""
    with h5py.File(path, "w", libver=libver) as hdf:
        if scratch_object:
            hdf.create_dataset("/Scratch/Temporary", data=[0] * 4096)
        geometry = hdf.create_group("Geometry")
        geometry.attrs["Geometry Time"] = stamp
        for name in order:
            data = payload if name == "Alpha" else (4.0, 5.0)
            geometry.create_dataset(name, data=data).attrs["Units"] = "ft"
        if scratch_object:
            del hdf["/Scratch"]


def relaid(path: Path):
    write_geometry(path, order=("Beta", "Alpha"), libver="latest", scratch_object=True)


class ContainerOnlyExternalInputs(unittest.TestCase):
    def bundle(self, scratch, native_geometry, rust_geometry):
        native, rust = Path(scratch) / "native", Path(scratch) / "rust"
        for folder, geometry in ((native, native_geometry), (rust, rust_geometry)):
            folder.mkdir()
            with h5py.File(folder / "Proj.p02.tmp.hdf", "w") as hdf:
                hdf.create_group("Event Conditions").attrs["Completed Successfully"] = "True"
                hdf.create_dataset("Plan", data=[1])
            for name in ("Proj.b02", "Proj.x02"):
                (folder / name).write_bytes(b"sidecar")
            geometry(folder / GEOMETRY)
        return native, rust

    def report(self, native, rust):
        return compare(native, rust, "Proj", "02", "02", DEFAULT_ALLOWLIST)

    def test_equal_content_with_different_layout_is_container_only(self):
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(scratch, write_geometry, relaid)
            self.assertNotEqual((native / GEOMETRY).read_bytes(), (rust / GEOMETRY).read_bytes())
            report = self.report(native, rust)
            entry = report["external_inputs"][GEOMETRY]
            self.assertTrue(report["equivalent"])
            self.assertTrue(entry["equivalent"])
            self.assertEqual(entry["note"], "container_only")
            self.assertNotEqual(entry["native"]["sha256"], entry["rust"]["sha256"])
            self.assertTrue(entry["hdf"]["equivalent"])
            self.assertEqual(entry["hdf"]["dataset_count"], 2)
            self.assertEqual(entry["hdf"]["ignored_attributes"], [])
            self.assertEqual(report["container_only"], [GEOMETRY])

    def test_identical_bytes_carry_no_note(self):
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(scratch, write_geometry, write_geometry)
            shutil.copyfile(native / GEOMETRY, rust / GEOMETRY)
            report = self.report(native, rust)
            self.assertTrue(report["equivalent"])
            self.assertNotIn("note", report["external_inputs"][GEOMETRY])
            self.assertEqual(report["container_only"], [])

    def test_payload_difference_is_not_equivalent(self):
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(
                scratch, write_geometry, lambda path: write_geometry(path, payload=(1.0, 2.0, 3.5)))
            report = self.report(native, rust)
            entry = report["external_inputs"][GEOMETRY]
            self.assertFalse(report["equivalent"])
            self.assertFalse(entry["equivalent"])
            self.assertNotIn("note", entry)
            self.assertEqual(entry["hdf"]["differences"]["payload_differences"], 1)
            self.assertEqual(report["container_only"], [])

    def test_allowlisted_attribute_difference_is_not_equivalent(self):
        # ("/Geometry", "Geometry Time") is on DEFAULT_ALLOWLIST; container_only applies no allowlist.
        self.assertIn(("/Geometry", "Geometry Time"), DEFAULT_ALLOWLIST)
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(
                scratch, write_geometry,
                lambda path: write_geometry(path, stamp="2026-06-01 12:00:00"))
            report = self.report(native, rust)
            entry = report["external_inputs"][GEOMETRY]
            self.assertFalse(report["equivalent"])
            self.assertFalse(entry["equivalent"])
            self.assertEqual(entry["hdf"]["differences"]["attribute_differences"], 1)
            self.assertEqual(report["container_only"], [])

    def test_non_hdf_file_with_different_bytes_stays_byte_exact(self):
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(scratch, write_geometry, write_geometry)
            shutil.copyfile(native / GEOMETRY, rust / GEOMETRY)
            for folder, content in ((native, b"flow,1\n"), (rust, b"flow,2\n")):
                (folder / "Proj.dss").write_bytes(content)
            report = self.report(native, rust)
            entry = report["external_inputs"]["Proj.dss"]
            self.assertFalse(report["equivalent"])
            self.assertFalse(entry["equivalent"])
            self.assertNotIn("hdf", entry)
            self.assertNotIn("note", entry)

    def test_missing_candidate_file_is_not_equivalent(self):
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(scratch, write_geometry, write_geometry)
            shutil.copyfile(native / GEOMETRY, rust / GEOMETRY)
            (native / "Proj.dss").write_bytes(b"flow")
            (rust / "build-receipt.json").write_text(
                '{"outputs": [{"path": "Proj.dss"}]}', encoding="utf-8")
            report = self.report(native, rust)
            self.assertFalse(report["external_inputs"]["Proj.dss"]["equivalent"])
            self.assertFalse(report["equivalent"])

    def test_sidecars_stay_byte_exact(self):
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(scratch, write_geometry, write_geometry)
            shutil.copyfile(native / GEOMETRY, rust / GEOMETRY)
            (rust / "Proj.x02").write_bytes(b"sidecar!")
            report = self.report(native, rust)
            self.assertFalse(report["sidecars"]["Proj.x02"]["equivalent"])
            self.assertFalse(report["equivalent"])

    def test_cli_notes_container_only_on_stderr_and_exits_zero(self):
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(scratch, write_geometry, relaid)
            out, err = StringIO(), StringIO()
            argv = ["compare_bundle.py", str(native), str(rust), "Proj", "02", "02"]
            with mock.patch("sys.argv", argv), redirect_stdout(out), redirect_stderr(err):
                code = main()
            self.assertEqual(code, 0)
            self.assertIn("container_only", err.getvalue())
            self.assertIn(GEOMETRY, err.getvalue())


AREA_A, AREA_B = "BaldEagleCr", "Upper 2D Area"
STAMPS = ("Land Cover Date Last Modified", "Land Cover File Date",
          "Property Tables Last Computed", "Terrain File Date")


def write_plan_hdf(path: Path, stamp="01Jan2026 00:00:00", *, extra=None, missing=None, payload=(1.0, 2.0)):
    """A plan HDF with two 2D flow areas that carry the four per-area stamps."""
    with h5py.File(path, "w") as hdf:
        hdf.create_group("Event Conditions").attrs["Completed Successfully"] = "True"
        areas = hdf.create_group("/Geometry/2D Flow Areas")
        for area in (AREA_A, AREA_B):
            group = areas.create_group(area)
            for name in STAMPS:
                if (area, name) != missing:
                    group.attrs[name] = stamp
            group.create_dataset("Cells", data=payload)
            group.attrs["Data Date"] = "05Jan2026 00:00:00"
        if extra:
            extra(hdf)


class ScopedFastPreprocessAllowlist(unittest.TestCase):
    """The four per-area stamps are allowed only for geometry_source fast-preprocess."""

    def bundle(self, scratch, rust_writer):
        native, rust = Path(scratch) / "native", Path(scratch) / "rust"
        for folder, writer in ((native, write_plan_hdf), (rust, rust_writer)):
            folder.mkdir()
            writer(folder / "Proj.p02.tmp.hdf")
            for name in ("Proj.b02", "Proj.x02"):
                (folder / name).write_bytes(b"sidecar")
        return native, rust

    def report(self, native, rust, source="native"):
        return compare(native, rust, "Proj", "02", "02", DEFAULT_ALLOWLIST, source)

    def test_names_are_exactly_the_four_stamps(self):
        from compare_bundle import SCOPED_FAST_PREPROCESS_ATTRIBUTES
        self.assertEqual(SCOPED_FAST_PREPROCESS_ATTRIBUTES, STAMPS)
        for pair in DEFAULT_ALLOWLIST:
            self.assertNotIn(pair[1], STAMPS)

    def test_stamps_differ_allowed_only_for_fast_preprocess(self):
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(scratch, lambda p: write_plan_hdf(p, "15Oct2015 10:15:08"))
            fast = self.report(native, rust, "fast-preprocess")
            self.assertTrue(fast["equivalent"], fast["hdf"]["attribute_differences"])
            self.assertEqual(fast["geometry_source"], "fast-preprocess")
            self.assertEqual(len(fast["scoped_allowlist"]), 2 * len(STAMPS))
            self.assertEqual(len(fast["scoped_allowlist_used"]), 2 * len(STAMPS))
            self.assertEqual(fast["allowlist"], [list(p) for p in DEFAULT_ALLOWLIST])
            # The same difference on a native-sourced build is still reported.
            plain = self.report(native, rust, "native")
            self.assertFalse(plain["equivalent"])
            self.assertEqual(plain["scoped_allowlist"], [])
            self.assertEqual(len(plain["hdf"]["attribute_differences"]), 2 * len(STAMPS))
            self.assertFalse(self.report(native, rust)["equivalent"])

    def test_only_the_four_names_and_only_value_differences(self):
        with TemporaryDirectory() as scratch:
            def other(path):
                write_plan_hdf(path, "15Oct2015 10:15:08")
                with h5py.File(path, "r+") as hdf:
                    hdf[f"{AREAS}/{AREA_A}"].attrs["Data Date"] = "06Jan2026 00:00:00"
            native, rust = self.bundle(scratch, other)
            report = self.report(native, rust, "fast-preprocess")
            self.assertFalse(report["equivalent"])
            self.assertEqual([d["attribute"] for d in report["hdf"]["attribute_differences"]],
                             [[f"{AREAS}/{AREA_A}", "Data Date"]])

    def test_missing_scoped_attribute_stays_a_difference(self):
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(
                scratch, lambda p: write_plan_hdf(p, missing=(AREA_A, "Terrain File Date")))
            report = self.report(native, rust, "fast-preprocess")
            self.assertFalse(report["equivalent"])
            self.assertEqual(report["scoped_allowlist_violations"][0]["reason"], "missing_attribute")

    def test_payload_stays_bitwise(self):
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(
                scratch, lambda p: write_plan_hdf(p, "15Oct2015 10:15:08", payload=(1.0, 2.5)))
            report = self.report(native, rust, "fast-preprocess")
            self.assertFalse(report["equivalent"])
            self.assertEqual(len(report["hdf"]["payload_differences"]), 2)

    def test_same_names_elsewhere_are_not_allowed(self):
        def nested(hdf):
            hdf.create_group(f"{AREAS}/{AREA_A}/Sub").attrs["Terrain File Date"] = "x"
            hdf.create_group("/Plan Data").attrs["Terrain File Date"] = "x"

        def nested_other(hdf):
            hdf.create_group(f"{AREAS}/{AREA_A}/Sub").attrs["Terrain File Date"] = "y"
            hdf.create_group("/Plan Data").attrs["Terrain File Date"] = "y"

        with TemporaryDirectory() as scratch:
            native, rust = Path(scratch) / "native", Path(scratch) / "rust"
            for folder, extra in ((native, nested), (rust, nested_other)):
                folder.mkdir()
                write_plan_hdf(folder / "Proj.p02.tmp.hdf", extra=extra)
                for name in ("Proj.b02", "Proj.x02"):
                    (folder / name).write_bytes(b"sidecar")
            report = self.report(native, rust, "fast-preprocess")
            self.assertFalse(report["equivalent"])
            self.assertEqual(sorted(d["attribute"][0] for d in report["hdf"]["attribute_differences"]),
                             sorted(["/Plan Data", f"{AREAS}/{AREA_A}/Sub"]))

    def test_unknown_source_is_an_input_error(self):
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(scratch, write_plan_hdf)
            with self.assertRaises(ValueError):
                self.report(native, rust, None)
            with self.assertRaises(ValueError):
                self.report(native, rust, "Fast-Preprocess")

    def test_cli_reads_geometry_source_from_the_build_report(self):
        import json
        with TemporaryDirectory() as scratch:
            native, rust = self.bundle(scratch, lambda p: write_plan_hdf(p, "15Oct2015 10:15:08"))
            argv = ["compare_bundle.py", str(native), str(rust), "Proj", "02", "02"]
            for source, code in (("fast-preprocess", 0), ("native", 1)):
                report = Path(scratch) / f"{source}.json"
                report.write_text(json.dumps({"verdict": "written", "geometry_source": source}))
                with mock.patch("sys.argv", argv + ["--build-report", str(report)]), \
                        redirect_stdout(StringIO()), redirect_stderr(StringIO()):
                    self.assertEqual(main(), code, source)
            for bad in ({"verdict": "refused"}, {"verdict": "written"}):
                report = Path(scratch) / "bad.json"
                report.write_text(json.dumps(bad))
                with mock.patch("sys.argv", argv + ["--build-report", str(report)]), \
                        redirect_stdout(StringIO()), redirect_stderr(StringIO()):
                    self.assertEqual(main(), 2, bad)
            # No report: native.
            with mock.patch("sys.argv", argv), redirect_stdout(StringIO()), redirect_stderr(StringIO()):
                self.assertEqual(main(), 1)


if __name__ == "__main__":
    unittest.main()
