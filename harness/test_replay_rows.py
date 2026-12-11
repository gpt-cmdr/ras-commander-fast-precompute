"""Tests for the draft-replay driver and its row manifest."""

import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

try:
    import h5py
except ImportError:  # the pull-request job has no h5py; the comparison test then skips
    h5py = None

import replay_rows
from replay_rows import ReplayError

ROOT = Path(__file__).resolve().parent.parent
BEGIN, END = "<!-- replay-rows-begin -->", "<!-- replay-rows-end -->"


def rows():
    return replay_rows.load_rows(replay_rows.DEFAULT_ROWS)


class ManifestTests(unittest.TestCase):
    def test_counts(self):
        by_kind = {}
        for row in rows():
            by_kind[row["kind"]] = by_kind.get(row["kind"], 0) + 1
        self.assertEqual(by_kind["stock"], 92)
        self.assertEqual(by_kind["one-core-bald"], 11)
        self.assertEqual(by_kind["one-core-ledger"], 5)
        self.assertEqual(by_kind["fp-chain"], 7)
        self.assertEqual(len(rows()), 117)

    def test_no_private_paths_or_job_numbers(self):
        text = replay_rows.DEFAULT_ROWS.read_text(encoding="utf-8")
        drives = [letter + ":" for letter in "CDHRZ"]
        for needle in ["\\\\", ":/", "/" + "mnt/", "/" + "scratch", "fim" + "-nas", "192." + "168"] + drives:
            self.assertNotIn(needle, text, needle)

    def test_stock_rows_record_native_outputs(self):
        for row in rows():
            if row["kind"] in ("stock", "ebfe", "ebfe-one-core"):
                names = set(row["native_outputs"])
                self.assertTrue(any(n.endswith(".tmp.hdf") for n in names), row["id"])
                self.assertTrue(all(len(v) == 64 for v in row["native_outputs"].values()), row["id"])

    def test_docs_table_lists_exactly_the_manifest_rows(self):
        text = (ROOT / "docs" / "releasing.md").read_text(encoding="utf-8")
        self.assertIn(BEGIN, text)
        block = text.split(BEGIN, 1)[1].split(END, 1)[0]
        documented = [line.split("|")[1].strip().strip("`") for line in block.splitlines()
                      if line.startswith("| `")]
        self.assertEqual(sorted(documented), sorted(row["id"] for row in rows()))


DAVIS_EIGHT = {
    ("/Geometry/2D Flow Areas/DS Channel", "Data Date"),
    ("/Geometry/2D Flow Areas/DS Channel", "Property Tables Last Computed"),
    ("/Geometry/2D Flow Areas/DS Channel", "Terrain File Date"),
    ("/Geometry/2D Flow Areas/area2", "Data Date"),
    ("/Geometry/2D Flow Areas/area2", "Property Tables Last Computed"),
    ("/Geometry/2D Flow Areas/area2", "Terrain File Date"),
    ("/Geometry/Pipe Networks/Davis", "Data Date"),
    ("/Geometry/Pipe Networks/Davis", "Property Tables Last Computed"),
}


def row(row_id):
    return next(r for r in rows() if r["id"] == row_id)


class ManifestRulingTests(unittest.TestCase):
    def test_davis_allows_exactly_eight_attributes_scoped_to_one_input_hash(self):
        davis = row("stock-702/davisstormsystem-p02")
        self.assertEqual({tuple(pair) for pair in davis["allow"]}, DAVIS_EIGHT)
        self.assertEqual(len(davis["allow"]), 8)
        self.assertEqual(list(davis["allow_if_input_sha256"]), ["DavisStormSystem.g02.hdf"])
        self.assertEqual(len(davis["allow_if_input_sha256"]["DavisStormSystem.g02.hdf"]), 64)

    def test_only_davis_and_chippewa_carry_row_exceptions(self):
        self.assertEqual(sorted(r["id"] for r in rows() if r.get("allow")),
                         ["stock-702/chippewa-2d-p02", "stock-702/davisstormsystem-p02"])

    def test_junction_p04_excludes_the_leftover_outputs(self):
        self.assertEqual(row("stock-702/junctionhydraulics-p04")["exclude_from_input"],
                         ["rust.b", "rust.hdf", "rust.x"])

    def test_stock_bald_p03_and_p06_expect_a_refusal_with_a_key(self):
        for plan in ("p03", "p06"):
            entry = row(f"stock-702/baldeagledambrk-{plan}-baldeaglecrkmulti2d")
            self.assertEqual(entry["expected"], "refused")
            self.assertEqual(entry["expected_refusal_key"], "input.fingerprint")

    def test_one_core_rows_take_their_geometry_from_the_native_folder(self):
        for plan, geometry in (("p01", "g01"), ("p03", "g02"), ("p04", "g03")):
            args = row(f"one-core/contexp-{plan}")["build_args"]
            self.assertEqual(args[args.index("--geometry-refresh") + 1], f"{{native}}/ContExp.{geometry}.hdf")
        for plan in ("p01", "p02", "p03", "p04", "p06", "p19"):
            args = row(f"one-core/baldeaglecrkmulti2d-{plan}")["build_args"]
            self.assertEqual(args, ["--host-processors", "1", "--cores", "1", "--primary-geometry"])


class DriverTests(unittest.TestCase):
    def test_render_args_native_placeholder(self):
        self.assertEqual(replay_rows.render_args(["--geometry-refresh", "{native}/P.g01.hdf"],
                                                 {"native": Path("/n")}),
                         ["--geometry-refresh", str(Path("/n")) + "/P.g01.hdf"])
        with self.assertRaises(ReplayError):
            replay_rows.render_args(["{native}/P.g01.hdf"], {})

    def test_select_rows(self):
        all_rows = rows()
        self.assertEqual(len(replay_rows.select_rows(all_rows, [])), len(all_rows))
        self.assertEqual(len(replay_rows.select_rows(all_rows, ["stock-702"])), 92)
        self.assertEqual([r["id"] for r in replay_rows.select_rows(all_rows, ["ebfe/amite-wa2-p01"])],
                         ["ebfe/amite-wa2-p01"])
        with self.assertRaises(ReplayError):
            replay_rows.select_rows(all_rows, ["no-such-row"])

    def test_render_args(self):
        self.assertEqual(replay_rows.render_args(["--frozen-geometry-ledger", "{ledger}"], {"ledger": "L"}),
                         ["--frozen-geometry-ledger", "L"])
        with self.assertRaises(ReplayError):
            replay_rows.render_args(["{ledger}"], {})

    def test_stage_skips_native_outputs_and_keeps_mtime(self):
        with TemporaryDirectory() as tmp:
            source, target = Path(tmp, "s"), Path(tmp, "t")
            source.mkdir()
            target.mkdir()
            (source / "P.prj").write_bytes(b"x")
            (source / "P.b01").write_bytes(b"y")
            import os
            os.utime(source / "P.prj", (1_700_000_000, 1_700_000_000))
            self.assertEqual(replay_rows.stage_inputs(source, target, {"P.b01"}), 1)
            self.assertFalse((target / "P.b01").exists())
            self.assertEqual(int((target / "P.prj").stat().st_mtime), 1_700_000_000)

    def test_unlocated_and_native_mismatch_never_pass(self):
        row = {"id": "stock-702/x", "kind": "stock", "plan_file": "P.p01", "stem": "P", "plan": "01",
               "native_location": "stock-702/x", "native_outputs": {"P.b01": "0" * 64}}
        with TemporaryDirectory() as tmp:
            out = Path(tmp, "out")
            missing = replay_rows.run_row(row, {}, Path("b"), Path("w"), out, {})
            self.assertEqual(missing["status"], "unlocated")
            native = Path(tmp, "native")
            native.mkdir()
            (native / "P.b01").write_bytes(b"data")
            wrong = replay_rows.run_row(row, {"stock-702/x": str(native)}, Path("b"), Path("w"), out, {})
            self.assertEqual(wrong["status"], "native-mismatch")
            self.assertEqual(replay_rows.summarize([missing, wrong])["exit"], 1)

    def test_input_hash_scope_applies_the_row_exceptions_only_to_that_input(self):
        davis = row("stock-702/davisstormsystem-p02")
        name, digest = next(iter(davis["allow_if_input_sha256"].items()))
        with TemporaryDirectory() as tmp:
            staged = Path(tmp)
            (staged / name).write_bytes(b"some other geometry cache")
            self.assertEqual(replay_rows.row_allowlist(davis, staged), ())
            self.assertEqual(replay_rows.check_staged_hashes(staged, {name: digest})[0].split()[0], name)
            (staged / name).unlink()
            self.assertEqual(replay_rows.row_allowlist(davis, staged), ())  # a missing file never grants
            # A file that has the row's hash gets the eight exceptions: stand in a row whose
            # recorded hash is the hash of a file written here.
            (staged / name).write_bytes(b"the qualified geometry cache")
            fake = dict(davis, allow_if_input_sha256={name: replay_rows.sha256_file(staged / name)})
            self.assertEqual({tuple(p) for p in replay_rows.row_allowlist(fake, staged)}, DAVIS_EIGHT)

    @unittest.skipIf(h5py is None, "h5py is not installed")
    def test_a_ninth_differing_attribute_fails_and_so_does_an_unscoped_input(self):
        from compare_bundle import DEFAULT_ALLOWLIST
        from hdf_compare import compare_hdf
        davis = row("stock-702/davisstormsystem-p02")
        eight = sorted(DAVIS_EIGHT)

        def write(path, value, extra=None):
            with h5py.File(path, "w") as hdf:
                for group, attribute in eight:
                    hdf.require_group(group).attrs[attribute] = value
                if extra:
                    hdf.require_group(extra[0]).attrs[extra[1]] = value + "-extra"
                hdf.require_group("/Geometry").attrs["Geometry Time"] = value

        with TemporaryDirectory() as tmp:
            native, same_eight, ninth = (Path(tmp) / n for n in ("native.hdf", "eight.hdf", "ninth.hdf"))
            write(native, "30Nov2026 10:00:00")
            write(same_eight, "01Dec2026 11:00:00")
            write(ninth, "01Dec2026 11:00:00", extra=("/Geometry/Pipe Networks/Davis", "Terrain File Date"))
            name = next(iter(davis["allow_if_input_sha256"]))
            staged = Path(tmp) / "staged"
            staged.mkdir()
            (staged / name).write_bytes(b"x")
            matching = dict(davis, allow_if_input_sha256={name: replay_rows.sha256_file(staged / name)})
            allowed = DEFAULT_ALLOWLIST + replay_rows.row_allowlist(matching, staged)
            self.assertTrue(compare_hdf(native, same_eight, ignored_attributes=allowed)["equivalent"])
            # A ninth differing attribute is not on the list: the comparison fails.
            self.assertFalse(compare_hdf(native, ninth, ignored_attributes=allowed)["equivalent"])
            # The same eight differences on an input whose hash is not the row's: default list only.
            (staged / name).write_bytes(b"y")
            unscoped = DEFAULT_ALLOWLIST + replay_rows.row_allowlist(matching, staged)
            self.assertEqual(unscoped, DEFAULT_ALLOWLIST)
            self.assertFalse(compare_hdf(native, same_eight, ignored_attributes=unscoped)["equivalent"])

    def test_expectations(self):
        refused_row = {"expected": "refused", "expected_refusal_key": "input.fingerprint"}
        self.assertTrue(replay_rows.meets_expectation(
            refused_row, {"status": "refused", "refusal_key": "input.fingerprint"}))
        self.assertFalse(replay_rows.meets_expectation(
            refused_row, {"status": "refused", "refusal_key": "input.refused"}))
        self.assertFalse(replay_rows.meets_expectation(refused_row, {"status": "equivalent"}))
        self.assertTrue(replay_rows.meets_expectation({"expected": "equivalent"}, {"status": "equivalent"}))
        self.assertTrue(replay_rows.meets_expectation({"expected": "equivalent-under-allowlist"},
                                                      {"status": "equivalent"}))
        self.assertFalse(replay_rows.meets_expectation({"expected": "equivalent"}, {"status": "refused"}))
        # An expected refusal does not make the run fail; an unexpected one does.
        self.assertEqual(replay_rows.summarize([{"status": "equivalent"},
                                                {"status": "refused", "as_expected": True}])["exit"], 0)
        self.assertEqual(replay_rows.summarize([{"status": "refused", "as_expected": False}])["exit"], 1)

    def test_a_staged_input_that_is_not_the_recorded_file_is_never_a_pass(self):
        entry = {"id": "fp-chain/x", "kind": "fp-chain", "plan_file": "P.p01", "stem": "P", "plan": "01",
                 "native_location": "fp-chain/x", "input_location": "fp-chain/x-inputs",
                 "native_outputs": {}, "input_sha256": {"P.g01.hdf": "0" * 64}}
        with TemporaryDirectory() as tmp:
            native, inputs = Path(tmp, "n"), Path(tmp, "i")
            native.mkdir()
            inputs.mkdir()
            (inputs / "P.g01.hdf").write_bytes(b"not the recorded geometry file")
            result = replay_rows.run_row(entry, {"fp-chain/x": str(native), "fp-chain/x-inputs": str(inputs)},
                                         Path("b"), Path("w"), Path(tmp, "out"), {})
            self.assertEqual(result["status"], "input-mismatch")
            self.assertFalse(result["as_expected"])

    def test_summarize(self):
        ok = {"status": "equivalent"}
        self.assertEqual(replay_rows.summarize([ok, ok])["exit"], 0)
        self.assertEqual(replay_rows.summarize([{"status": "unlocated"}])["exit"], 3)
        self.assertEqual(replay_rows.summarize([ok, {"status": "unlocated"}])["exit"], 1)
        self.assertEqual(replay_rows.summarize([ok, {"status": "different"}])["exit"], 1)

    def test_rejects_private_looking_ids(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp, "rows.json")
            row = {"id": "stock-702/x", "kind": "stock", "plan_file": "P.p01", "stem": "P", "plan": "01",
                   "native_location": "C" + ":/somewhere"}
            path.write_text(json.dumps({"rows": [row]}), encoding="utf-8")
            with self.assertRaises(ReplayError):
                replay_rows.load_rows(path)


if __name__ == "__main__":
    unittest.main()
