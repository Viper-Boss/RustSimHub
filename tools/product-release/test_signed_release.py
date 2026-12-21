#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Run the real updater for both boards using temporary test keys and fake ELF."""
import json
import os
from pathlib import Path
import tempfile
import unittest

import signed_release as sr


class SignedReleaseTests(unittest.TestCase):
    def setUp(self):
        if not all(os.environ.get(name) for name in
                   ("RSH_UFI003_TEST_UPDATER", "RSH_UFI001C_TEST_UPDATER")):
            self.skipTest("set both real board updater paths")
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.updaters = {
            board: Path(os.environ[variable])
            for board, variable in [
                ("ufi003-v02", "RSH_UFI003_TEST_UPDATER"),
                ("ufi001c", "RSH_UFI001C_TEST_UPDATER"),
            ]
        }
        self.source = json.loads(sr.run(self.updaters["ufi003-v02"], "--build-info"))[
            "source_archive_sha256"]
        self.payloads = self.root / "payloads"
        self.payloads.mkdir()
        names = ("rustsimhub-core", "simhubctl", "rustsimhub-edge",
                 "rustsimhub-audio-alsa", "rustsimhub-forwarder", "Opus-COPYING.txt")
        for name in names:
            data = bytearray(64)
            data[:7] = b"\x7fELF\x02\x01\x01"
            data[16], data[18], data[52] = 2, 183, 64
            (self.payloads / name).write_bytes(data if not name.endswith(".txt") else b"license")

    def build(self, board, path="output", epoch=205, floor=204, format=2):
        return sr.build(
            updater=self.updaters[board],
            opposite_updater=self.updaters[next(other for other in self.updaters if other != board)],
            board=board, source=self.source, epoch=epoch, floor=floor, schema=6,
            payloads=self.payloads, output=self.root / path, test_key=True, format=format)

    def test_valid_sign_and_verify_both_boards(self):
        for board in self.updaters:
            for format in (1, 2):
                output = f"{board}-{format}"
                result = self.build(board, output, format=format)
                self.assertFalse(result["release_ready"])
                self.assertTrue(result["test_key"])
                root = self.root / output
                bundle = root / result["artifacts"][0]["name"]
                self.assertTrue(bundle.name.startswith("TEST-ONLY-"))
                self.assertFalse((root / "release.seed").exists())
                verified = sr.verified_manifest(self.updaters[board], root / "TEST-ONLY-release.public",
                                                bundle, board, 204, 6)
                self.assertEqual(verified["format"], format)
                with self.assertRaises(ValueError):
                    sr.verified_manifest(self.updaters[board], root / "TEST-ONLY-release.public",
                                         bundle, board, 205, 6)
                with self.assertRaises(ValueError):
                    sr.verified_manifest(self.updaters[board], root / "TEST-ONLY-release.public",
                                         bundle, board, 204, 5)
                damaged = root / "tampered"
                contents = bundle.read_bytes()
                damaged.write_bytes(contents[:-1] + bytes([contents[-1] ^ 1]))
                with self.assertRaises(ValueError):
                    sr.verified_manifest(self.updaters[board], root / "TEST-ONLY-release.public",
                                         damaged, board, 204, 6)

    def test_wrong_payload_machine_and_epoch_are_rejected(self):
        with self.assertRaises(ValueError):
            self.build("ufi001c", epoch=204)
        artifact = self.payloads / "rustsimhub-core"
        raw = bytearray(artifact.read_bytes())
        raw[18] = 62
        artifact.write_bytes(raw)
        with self.assertRaises(ValueError):
            self.build("ufi001c")
        self.assertFalse((self.root / "output").exists())

    def test_existing_output_is_protected(self):
        folder = self.root / "output"
        folder.mkdir()
        marker = folder / "retained"
        marker.write_bytes(b"original")
        with self.assertRaises(FileExistsError):
            self.build("ufi003-v02")
        self.assertEqual(marker.read_bytes(), b"original")


if __name__ == "__main__":
    unittest.main()
