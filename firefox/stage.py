#!/usr/bin/env python3
"""Stage one unlisted Mozilla download and its Firefox update index, without publishing."""
import hashlib
import json
from pathlib import Path
import re
import shutil
import sys
import zipfile

ROOT = Path(__file__).resolve().parent
EXTENSION = ROOT / "extension"
RELEASE = "https://github.com/fagioli/FeedLizard-COSMIC/releases/download/firefox"
ADDON = "feedlizard@fagioli.github.io"


def update_index(version, digest):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError("Expected a three-part extension version")
    entry = {
        "version": version,
        "update_link": f"{RELEASE}/feedlizard-{version}.xpi",
        "update_hash": f"sha256:{digest}",
    }
    return {"addons": {ADDON: {"updates": [entry]}}}


def stage(source, dest):
    # Only run on web-ext sign output. These are consistency checks.
    # Firefox is responsible for authenticating Mozilla's signature.
    with zipfile.ZipFile(source) as archive:
        entries = archive.namelist()
        expected = {path.name for path in EXTENSION.iterdir() if path.is_file()}
        if len(set(entries)) != len(entries):
            raise ValueError("Duplicate extension entry")
        packaged = {name for name in entries if not name.startswith("META-INF/")}
        if packaged != expected:
            raise ValueError("Unexpected extension contents")
        manifest = json.loads(archive.read("manifest.json"))
        if manifest != json.loads((EXTENSION / "manifest.json").read_text()):
            raise ValueError("Unexpected manifest")
        gecko = manifest["browser_specific_settings"]["gecko"]
        if gecko["id"] != ADDON or gecko["update_url"] != RELEASE + "/updates.json":
            raise ValueError("Unexpected update channel")
        if not {"META-INF/mozilla.rsa", "META-INF/mozilla.sf"} <= set(entries):
            raise ValueError("Missing Mozilla signature files")
        for name in expected - {"manifest.json"}:
            if archive.read(name) != (EXTENSION / name).read_bytes():
                raise ValueError(f"Extension source differs from {name}")
    version = manifest["version"]
    updates = update_index(version, hashlib.sha256(source.read_bytes()).hexdigest())
    dest.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, dest / f"feedlizard-{version}.xpi")
    (dest / "updates.json").write_text(json.dumps(updates, indent=2) + "\n")


if __name__ == "__main__":
    if len(sys.argv) != 2 or Path(sys.argv[1]).suffix != ".xpi":
        sys.exit("Pass exactly one signed Mozilla .xpi")
    stage(Path(sys.argv[1]), ROOT.parent / "dist" / "firefox-release")
