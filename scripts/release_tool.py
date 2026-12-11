#!/usr/bin/env python3
"""Checksums, draft release and verified publish for fast-precompute (standard library only).

The release is split so that the binary that was tested is the binary that ships:

    sums DIR                      write DIR/SHA256SUMS for every file in DIR and print its SHA-256
    create-draft --repo R --tag T --dir DIR
                                  create a DRAFT GitHub release holding exactly the files in DIR
                                  (including SHA256SUMS), then stop. Nothing is published.
    publish --repo R --tag T --sums-sha256 HEX --workdir DIR
                                  download the draft's assets, verify them, then publish the draft.
                                  Never builds anything.
    verify DIR --sums-sha256 HEX  check a directory of assets offline

`publish` refuses unless SHA256SUMS hashes to the expected value, every listed file matches its
line, and the draft holds no other asset. The GitHub token is read from GITHUB_TOKEN.
"""
import argparse
import hashlib
import json
import os
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

SUMS = "SHA256SUMS"
TAG = re.compile(r"^v\d+\.\d+\.\d+(?:[-.][0-9A-Za-z.]+)?$")
HEX = re.compile(r"^[0-9a-f]{64}$")
LINE = re.compile(r"^([0-9a-f]{64})  ([^/\\\s][^/\\]*)$")
BODY = ("Experimental release; not for regulatory use. See CHANGELOG.md, docs/validation.md and "
        "docs/known-gaps.md. SHA-256 of SHA256SUMS: ")


class ReleaseError(Exception):
    pass


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def write_sums(directory: Path) -> str:
    """Write SHA256SUMS (LF, sorted, two spaces) for the files in `directory`; return its SHA-256."""
    files = sorted(p for p in directory.iterdir() if p.is_file() and p.name != SUMS)
    if not files:
        raise ReleaseError(f"no files to checksum in {directory}")
    text = "".join(f"{sha256_file(p)}  {p.name}\n" for p in files)
    sums = directory / SUMS
    sums.write_bytes(text.encode("utf-8"))
    return sha256_file(sums)


def parse_sums(text: str) -> dict:
    listed = {}
    for number, line in enumerate(text.splitlines(), 1):
        match = LINE.match(line)
        if not match:
            raise ReleaseError(f"{SUMS} line {number} is not '<sha256>  <file name>'")
        digest, name = match.groups()
        if name == SUMS or name in listed:
            raise ReleaseError(f"{SUMS} line {number} repeats or names itself: {name}")
        listed[name] = digest
    if not listed:
        raise ReleaseError(f"{SUMS} lists no files")
    return listed


def verify(directory: Path, expected_sums_sha256: str) -> dict:
    """Check SHA256SUMS against the expected hash, then every asset against SHA256SUMS."""
    expected = expected_sums_sha256.strip().lower()
    if not HEX.match(expected):
        raise ReleaseError("the expected SHA256SUMS hash is not 64 hex digits")
    sums = directory / SUMS
    if not sums.is_file():
        raise ReleaseError(f"{SUMS} is missing")
    actual = sha256_file(sums)
    if actual != expected:
        raise ReleaseError(f"{SUMS} hashes to {actual}, expected {expected}")
    listed = parse_sums(sums.read_bytes().decode("utf-8"))
    present = {p.name for p in directory.iterdir() if p.is_file()} - {SUMS}
    if present != set(listed):
        raise ReleaseError(f"assets differ from {SUMS}: only listed {sorted(set(listed) - present)}, "
                           f"only present {sorted(present - set(listed))}")
    for name, digest in sorted(listed.items()):
        found = sha256_file(directory / name)
        if found != digest:
            raise ReleaseError(f"{name} hashes to {found}, {SUMS} says {digest}")
    return listed


class _KeepAuthOffRedirect(urllib.request.HTTPRedirectHandler):
    """Asset downloads redirect to a signed storage URL, which must not receive the token."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        new = super().redirect_request(req, fp, code, msg, headers, newurl)
        if new is not None:
            new.remove_header("Authorization")
        return new


class GitHubApi:
    def __init__(self, repo: str, token: str, api: str = "https://api.github.com"):
        self.repo, self.token, self.api = repo, token, api.rstrip("/")

    def _request(self, method, url, data=None, headers=None, content_type="application/json"):
        request = urllib.request.Request(url, data=data, method=method)
        request.add_header("Authorization", f"Bearer {self.token}")
        request.add_header("Accept", "application/vnd.github+json")
        request.add_header("X-GitHub-Api-Version", "2022-11-28")
        if data is not None:
            request.add_header("Content-Type", content_type)
        for key, value in (headers or {}).items():
            request.add_header(key, value)
        opener = urllib.request.build_opener(_KeepAuthOffRedirect)
        try:
            with opener.open(request, timeout=300) as response:
                return response.read()
        except urllib.error.HTTPError as error:
            raise ReleaseError(f"{method} {url.split('?')[0]} failed: HTTP {error.code}") from None

    def list_releases(self):
        found, page = [], 1
        while True:
            chunk = json.loads(self._request("GET", f"{self.api}/repos/{self.repo}/releases?per_page=100&page={page}"))
            found += chunk
            if len(chunk) < 100:
                return found
            page += 1

    def create_draft(self, tag: str, body: str):
        payload = {"tag_name": tag, "name": tag, "draft": True, "prerelease": False, "body": body}
        return json.loads(self._request("POST", f"{self.api}/repos/{self.repo}/releases",
                                        json.dumps(payload).encode("utf-8")))

    def upload(self, release, path: Path):
        base = release["upload_url"].split("{")[0]
        self._request("POST", f"{base}?name={path.name}", path.read_bytes(),
                      content_type="application/octet-stream")

    def release(self, release_id):
        return json.loads(self._request("GET", f"{self.api}/repos/{self.repo}/releases/{release_id}"))

    def download(self, asset, destination: Path):
        destination.write_bytes(self._request("GET", asset["url"], headers={"Accept": "application/octet-stream"}))

    def publish(self, release_id):
        self._request("PATCH", f"{self.api}/repos/{self.repo}/releases/{release_id}",
                      json.dumps({"draft": False}).encode("utf-8"))


def create_draft_release(api, tag: str, directory: Path) -> str:
    """Create a draft release holding exactly the files in `directory`. Publishes nothing."""
    if not TAG.match(tag):
        raise ReleaseError(f"not a release tag: {tag!r}")
    files = sorted(p for p in directory.iterdir() if p.is_file())
    if SUMS not in {p.name for p in files}:
        raise ReleaseError(f"{SUMS} is missing; run `sums` first")
    sums_hash = sha256_file(directory / SUMS)
    verify(directory, sums_hash)
    if any(r.get("tag_name") == tag for r in api.list_releases()):
        raise ReleaseError(f"a release for {tag} already exists (draft or published); nothing was changed")
    release = api.create_draft(tag, BODY + sums_hash)
    if release.get("draft") is not True:
        raise ReleaseError("the new release is not a draft")
    for path in files:
        api.upload(release, path)
    uploaded = {a["name"] for a in api.release(release["id"]).get("assets", [])}
    if uploaded != {p.name for p in files}:
        raise ReleaseError(f"uploaded assets differ from the directory: {sorted(uploaded)}")
    return sums_hash


def publish_release(api, tag: str, expected_sums_sha256: str, workdir: Path) -> None:
    """Verify the draft's assets, then publish it. Refuses on any difference; never rebuilds."""
    if not TAG.match(tag):
        raise ReleaseError(f"not a release tag: {tag!r}")
    drafts = [r for r in api.list_releases() if r.get("tag_name") == tag]
    if len(drafts) != 1:
        raise ReleaseError(f"expected one release for {tag}, found {len(drafts)}")
    release = drafts[0]
    if release.get("draft") is not True:
        raise ReleaseError(f"{tag} is already published; nothing to do")
    workdir.mkdir(parents=True, exist_ok=True)
    if any(workdir.iterdir()):
        raise ReleaseError(f"work directory {workdir} is not empty")
    for asset in api.release(release["id"]).get("assets", []):
        name = asset["name"]
        if "/" in name or "\\" in name or name in (".", ".."):
            raise ReleaseError(f"unsafe asset name {name!r}")
        api.download(asset, workdir / name)
    verify(workdir, expected_sums_sha256)
    api.publish(release["id"])


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    s = sub.add_parser("sums")
    s.add_argument("directory", type=Path)
    v = sub.add_parser("verify")
    v.add_argument("directory", type=Path)
    v.add_argument("--sums-sha256", required=True)
    c = sub.add_parser("create-draft")
    p = sub.add_parser("publish")
    for q in (c, p):
        q.add_argument("--repo", required=True)
        q.add_argument("--tag", required=True)
    c.add_argument("--dir", type=Path, required=True)
    p.add_argument("--sums-sha256", required=True)
    p.add_argument("--workdir", type=Path, required=True)
    args = parser.parse_args(argv)
    try:
        if args.command == "sums":
            print(write_sums(args.directory))
        elif args.command == "verify":
            listed = verify(args.directory, args.sums_sha256)
            print(f"verified {len(listed)} files")
        else:
            token = os.environ.get("GITHUB_TOKEN", "")
            if not token:
                raise ReleaseError("GITHUB_TOKEN is not set")
            api = GitHubApi(args.repo, token)
            if args.command == "create-draft":
                print(f"draft created for {args.tag}; SHA256SUMS sha256 {create_draft_release(api, args.tag, args.dir)}")
            else:
                publish_release(api, args.tag, args.sums_sha256, args.workdir)
                print(f"published {args.tag} after verifying every asset")
    except ReleaseError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
