# SPDX-License-Identifier: AGPL-3.0-only
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

from advisories import affected, interval, screen, version
from arm_evidence import ROOT, REPORT, go_archive, go_binary, read_binary, sha


class Screening(unittest.TestCase):
    def test_fixed_reopened_and_last_affected(self):
        events = [{"introduced": "0"}, {"fixed": "1.1.0"},
                  {"introduced": "2.0.0"}, {"last_affected": "2.0.2"}]
        for raw, expected in (("1.0.0", True), ("1.1.0", False), ("1.9.0", False),
                              ("2.0.0", True), ("2.0.2", True), ("2.0.3", False)):
            self.assertEqual(interval(events, version(raw)), expected)

    def test_semver(self):
        self.assertLess(version("v1.2.3-rc.9"), version("1.2.3-rc.10"))
        self.assertLess(version("v1.2.3-rc.10"), version("1.2.3"))
        self.assertEqual(version("v2.0.0+incompatible"), version("2.0.0"))

    def test_unsupported_is_not_clean(self):
        for kind in ("ECOSYSTEM", "GIT", "SEMVER"):
            row = {"ranges": [{"type": kind, "events": [{"introduced": "non-version"}]}]}
            self.assertEqual(affected(row, "v1.2.0"), "review")
            row["versions"] = ["1.2.0"]
            self.assertEqual(affected(row, "v1.2.0"), "match")

    def test_withdrawn_and_foreign_records(self):
        with tempfile.TemporaryDirectory() as tmp:
            archive = Path(tmp)/"db.zip"
            with ZipFile(archive, "w") as db:
                for key, eco in (("retired", "Go"), ("keep", "Go"), ("ignore", "crates.io")):
                    rec = {"id": key, "modified": "2026-01-01", "affected": [
                        {"package": {"name": "example", "ecosystem": eco}, "versions": ["1.2.3"]}]}
                    if key == "retired":
                        rec["withdrawn"] = rec["modified"]
                    db.writestr(key, json.dumps(rec))
            with self.assertRaisesRegex(ValueError, "mismatched"):
                screen(archive, "wrong", {})
            hits = screen(archive, "Go", {"example": ["v1.2.3"]})
            self.assertEqual(hits["findings"], [("example", "v1.2.3", "keep", "match")])

    def test_module_zip_requires_pinned_digest(self):
        with tempfile.TemporaryDirectory() as tmp:
            archive = Path(tmp)/"x.zip"
            with ZipFile(archive, "w") as z:
                z.writestr("x@v1.0.0/LICENSE", "changed")
            with self.assertRaisesRegex(ValueError, "Go checksum"):
                go_archive(archive, "x@v1.0.0", "h1:incorrect")

    def test_unlisted_runtime(self):
        with tempfile.TemporaryDirectory() as tmp:
            f = Path(tmp)/"candidate"
            f.write_bytes(b"\x7fELF\x02\x01" + bytes(12) + b"\xb7\x00")
            with patch("arm_evidence.subprocess.check_output", return_value=" (NEEDED) [other.so]"):
                with self.assertRaisesRegex(ValueError, "untracked runtime"):
                    read_binary(f)

    @patch("arm_evidence.read_binary", return_value={})
    def test_wrong_replacement(self, _):
        sample = "tool: go1.27.3\n\tdep\tgithub.com/nknorg/ncp-go\tv1.0.5\n\t=>\t./other\t(devel)"
        with patch("arm_evidence.subprocess.check_output", return_value=sample):
            with self.assertRaisesRegex(ValueError, "unexpected local replacement"):
                go_binary(Path("nkn-sdk-engine"), {("github.com/nknorg/ncp-go", "v1.0.5"): "sum"}, True)

    def test_evidence_binds_locks_and_notices(self):
        data = json.loads((ROOT/"docs/dependencies/arm64-evidence.json").read_bytes())
        self.assertFalse(data["release_approved"])
        self.assertEqual(sha(REPORT.read_bytes()), data["inventory_sha256"])
        for name, digest in data["sources"].items():
            self.assertEqual(sha((ROOT/name).read_bytes()), digest)
        self.assertEqual(sha((REPORT.parent/"rust-license-sources.json").read_bytes()),
                         data["license_pins_sha256"])
        self.assertEqual(sorted(n for n,v in data["rust_texts"].items() if not v),
                         data["rust_declaration_only"])
        self.assertEqual(set(data["osv"]), {"crates.io", "Go"})
        self.assertTrue(all(v["records"] > 0 for v in data["osv"].values()))
