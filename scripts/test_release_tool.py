"""Self-test for release_tool.py against an in-memory fake of the GitHub release API.

Run: python -I -m unittest discover -s scripts -p "test_*.py"
No network, no token, no tag.
"""
import hashlib
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release_tool as rt  # noqa: E402


class FakeApi:
    """Stands in for GitHubApi: keeps releases and asset bytes in memory."""

    def __init__(self, existing=None):
        self.releases = list(existing or [])
        self.blobs = {}
        self.published = []
        self.next_id = 1

    def list_releases(self):
        return [dict(r, assets=[dict(a) for a in r["assets"]]) for r in self.releases]

    def create_draft(self, tag, body):
        release = {"id": self.next_id, "tag_name": tag, "draft": True, "prerelease": False,
                   "body": body, "upload_url": "x", "assets": []}
        self.next_id += 1
        self.releases.append(release)
        return dict(release)

    def upload(self, release, path):
        stored = next(r for r in self.releases if r["id"] == release["id"])
        asset = {"name": path.name, "url": f"blob/{release['id']}/{path.name}"}
        stored["assets"].append(asset)
        self.blobs[asset["url"]] = path.read_bytes()

    def release(self, release_id):
        return next(dict(r) for r in self.releases if r["id"] == release_id)

    def download(self, asset, destination):
        destination.write_bytes(self.blobs[asset["url"]])

    def publish(self, release_id):
        next(r for r in self.releases if r["id"] == release_id)["draft"] = False
        self.published.append(release_id)


def make_assets(directory: Path):
    (directory / "fast-precompute-v0.1.0-linux-x86_64.tar.gz").write_bytes(b"linux archive")
    (directory / "fast-precompute-v0.1.0-windows-x86_64.zip").write_bytes(b"windows archive")
    (directory / "ras_commander_fast_precompute-0.1.0-py3-none-manylinux_2_28_x86_64.whl").write_bytes(b"wheel")
    return rt.write_sums(directory)


class ReleaseToolTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.dist = self.root / "dist"
        self.dist.mkdir()
        self.sums_sha = make_assets(self.dist)

    def test_sums_format_and_hash(self):
        text = (self.dist / rt.SUMS).read_bytes().decode()
        lines = text.splitlines()
        self.assertEqual(len(lines), 3)
        self.assertEqual(lines, sorted(lines, key=lambda s: s.split("  ", 1)[1]))
        self.assertNotIn("\r", text)
        self.assertEqual(self.sums_sha, hashlib.sha256(text.encode()).hexdigest())
        self.assertEqual(len(rt.verify(self.dist, self.sums_sha)), 3)

    def test_verify_rejects_wrong_sums_hash(self):
        with self.assertRaisesRegex(rt.ReleaseError, "hashes to"):
            rt.verify(self.dist, "0" * 64)
        with self.assertRaisesRegex(rt.ReleaseError, "64 hex"):
            rt.verify(self.dist, "abc")

    def test_verify_rejects_a_changed_asset(self):
        (self.dist / "fast-precompute-v0.1.0-linux-x86_64.tar.gz").write_bytes(b"rebuilt")
        with self.assertRaisesRegex(rt.ReleaseError, "tar.gz hashes to"):
            rt.verify(self.dist, self.sums_sha)

    def test_verify_rejects_an_extra_or_missing_asset(self):
        (self.dist / "extra.bin").write_bytes(b"x")
        with self.assertRaisesRegex(rt.ReleaseError, "assets differ"):
            rt.verify(self.dist, self.sums_sha)
        (self.dist / "extra.bin").unlink()
        (self.dist / "fast-precompute-v0.1.0-windows-x86_64.zip").unlink()
        with self.assertRaisesRegex(rt.ReleaseError, "assets differ"):
            rt.verify(self.dist, self.sums_sha)

    def test_verify_rejects_a_malformed_sums_file(self):
        sums = self.dist / rt.SUMS
        sums.write_bytes(b"deadbeef  ../escape\n")
        with self.assertRaisesRegex(rt.ReleaseError, "line 1"):
            rt.verify(self.dist, rt.sha256_file(sums))

    def test_create_draft_holds_exactly_the_files_and_publishes_nothing(self):
        api = FakeApi()
        sha = rt.create_draft_release(api, "v0.1.0", self.dist)
        self.assertEqual(sha, self.sums_sha)
        (release,) = api.releases
        self.assertTrue(release["draft"])
        self.assertFalse(release["prerelease"])
        self.assertEqual({a["name"] for a in release["assets"]}, {p.name for p in self.dist.iterdir()})
        self.assertEqual(api.published, [])
        self.assertIn(sha, release["body"])

    def test_create_draft_refuses_an_existing_release_or_a_bad_tag(self):
        api = FakeApi([{"id": 9, "tag_name": "v0.1.0", "draft": False, "assets": []}])
        with self.assertRaisesRegex(rt.ReleaseError, "already exists"):
            rt.create_draft_release(api, "v0.1.0", self.dist)
        with self.assertRaisesRegex(rt.ReleaseError, "not a release tag"):
            rt.create_draft_release(FakeApi(), "main", self.dist)

    def test_publish_flips_the_draft_after_verification(self):
        api = FakeApi()
        rt.create_draft_release(api, "v0.1.0", self.dist)
        work = self.root / "work"
        rt.publish_release(api, "v0.1.0", self.sums_sha, work)
        self.assertEqual(api.published, [1])
        self.assertFalse(api.releases[0]["draft"])

    def test_publish_refuses_and_leaves_the_draft_on_any_difference(self):
        api = FakeApi()
        rt.create_draft_release(api, "v0.1.0", self.dist)
        with self.assertRaises(rt.ReleaseError):
            rt.publish_release(api, "v0.1.0", "1" * 64, self.root / "w1")
        api.blobs["blob/1/fast-precompute-v0.1.0-linux-x86_64.tar.gz"] = b"swapped after the draft"
        with self.assertRaises(rt.ReleaseError):
            rt.publish_release(api, "v0.1.0", self.sums_sha, self.root / "w2")
        api.releases[0]["assets"].append({"name": "late.bin", "url": "blob/1/late.bin"})
        api.blobs["blob/1/late.bin"] = b"x"
        with self.assertRaises(rt.ReleaseError):
            rt.publish_release(api, "v0.1.0", self.sums_sha, self.root / "w3")
        self.assertEqual(api.published, [])
        self.assertTrue(api.releases[0]["draft"])

    def test_publish_refuses_a_missing_or_already_published_release(self):
        with self.assertRaisesRegex(rt.ReleaseError, "found 0"):
            rt.publish_release(FakeApi(), "v0.1.0", self.sums_sha, self.root / "w")
        api = FakeApi([{"id": 3, "tag_name": "v0.1.0", "draft": False, "assets": []}])
        with self.assertRaisesRegex(rt.ReleaseError, "already published"):
            rt.publish_release(api, "v0.1.0", self.sums_sha, self.root / "w")

    def test_publish_refuses_an_unsafe_asset_name(self):
        api = FakeApi([{"id": 4, "tag_name": "v0.1.0", "draft": True,
                        "assets": [{"name": "..", "url": "blob/4/x"}]}])
        with self.assertRaisesRegex(rt.ReleaseError, "unsafe"):
            rt.publish_release(api, "v0.1.0", self.sums_sha, self.root / "w")


if __name__ == "__main__":
    unittest.main()
