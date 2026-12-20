# SPDX-License-Identifier: MPL-2.0
"""Exercise archive consistency checks locally without signing or publishing."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
import warnings
import zipfile

import stage


class FirefoxReleaseTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.src = Path(temp.name) / "fixture.xpi"
        self.dest = Path(temp.name) / "out"
        self.entries = {p.name: p.read_bytes() for p in stage.EXTENSION.iterdir() if p.is_file()}

    def write_archive(self, *, signature_files=True, duplicate=False):
        with zipfile.ZipFile(self.src, "w") as z:
            for name, data in self.entries.items():
                z.writestr(name, data)
            if signature_files:
                # Inert placeholders only. Firefox verifies real signatures.
                z.writestr("META-INF/mozilla.rsa", b"fixture")
                z.writestr("META-INF/mozilla.sf", b"fixture")
            if duplicate:
                with warnings.catch_warnings():
                    warnings.filterwarnings("ignore", message="Duplicate name")
                    z.writestr("popup.js", self.entries["popup.js"])

    def test_index_matches_the_manifest_and_packaged_bytes(self):
        self.write_archive()
        stage.stage(self.src, self.dest)
        manifest = json.loads(self.entries["manifest.json"])
        gecko = manifest["browser_specific_settings"]["gecko"]
        index = json.loads((self.dest / "updates.json").read_text())
        [update] = index["addons"][gecko["id"]]["updates"]
        version = manifest["version"]
        name = f"feedlizard-{version}.xpi"
        self.assertEqual(update["version"], version)
        self.assertEqual(update["update_link"], gecko["update_url"].rsplit("/", 1)[0] + "/" + name)
        data = (self.dest / name).read_bytes()
        self.assertEqual(data, self.src.read_bytes())
        self.assertEqual(update["update_hash"], "sha256:" + hashlib.sha256(data).hexdigest())

    def test_unexpected_or_duplicate_entries_fail_before_staging(self):
        self.write_archive(duplicate=True)
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            stage.stage(self.src, self.dest)
        self.entries["unrelated.js"] = b"fixture"
        self.write_archive()
        with self.assertRaisesRegex(ValueError, "contents"):
            stage.stage(self.src, self.dest)
        self.assertFalse(self.dest.exists())

    def test_unsigned_or_changed_source_fails_before_staging(self):
        self.write_archive(signature_files=False)
        with self.assertRaisesRegex(ValueError, "signature files"):
            stage.stage(self.src, self.dest)
        self.entries["popup.js"] += b"\n"
        self.write_archive()
        with self.assertRaisesRegex(ValueError, "differs"):
            stage.stage(self.src, self.dest)
        self.assertFalse(self.dest.exists())
