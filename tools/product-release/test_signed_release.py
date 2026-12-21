#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline tests for RustSimHub RSHAPP01 signed release packaging & verification."""
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import signed_release as sr


def _dummy_payloads(fmt: int = 2) -> dict[str, bytes]:
    return {name: f"synthetic-{name}".encode("utf-8") for name in sr.expected_files(fmt)}


class SignedReleaseTests(unittest.TestCase):
    def test_valid_sign_and_verify_both_boards(self) -> None:
        seed = os.urandom(32)
        pub = sr.ed25519_public_key(seed)
        src_sha = "a" * 64
        for board in ("ufi003-v02", "ufi001c"):
            payloads = _dummy_payloads(2)
            manifest = sr.build_manifest(
                board=board,
                epoch=204,
                schema_min=6,
                schema_max=6,
                source_sha256=src_sha,
                payloads=payloads,
            )
            bundle = sr.pack_signed_bundle(manifest, seed, payloads)
            result = sr.verify_signed_bundle(
                bundle, pub, expected_board=board, device_schema=6, min_epoch=200
            )
            self.assertTrue(result["verified"])
            self.assertEqual(result["board"], board)
            self.assertEqual(result["arch"], "aarch64")
            self.assertEqual(result["upgrade_order"], ["nas", "sticks"])

    def test_wrong_board_rejected(self) -> None:
        seed = os.urandom(32)
        pub = sr.ed25519_public_key(seed)
        payloads = _dummy_payloads(2)
        manifest = sr.build_manifest(
            board="ufi003-v02",
            epoch=204,
            schema_min=6,
            schema_max=6,
            source_sha256="b" * 64,
            payloads=payloads,
        )
        bundle = sr.pack_signed_bundle(manifest, seed, payloads)
        with self.assertRaises(sr.ReleaseError) as ctx:
            sr.verify_signed_bundle(
                bundle, pub, expected_board="ufi001c", device_schema=6, min_epoch=200
            )
        self.assertEqual(ctx.exception.code, "board")

    def test_tampered_payload_and_bad_key_rejected(self) -> None:
        seed = os.urandom(32)
        pub = sr.ed25519_public_key(seed)
        other_pub = sr.ed25519_public_key(os.urandom(32))
        payloads = _dummy_payloads(2)
        manifest = sr.build_manifest(
            board="ufi001c",
            epoch=204,
            schema_min=6,
            schema_max=6,
            source_sha256="c" * 64,
            payloads=payloads,
        )
        bundle = sr.pack_signed_bundle(manifest, seed, payloads)
        tampered = bundle[:-1] + bytes([bundle[-1] ^ 0xFF])
        with self.assertRaises(sr.ReleaseError) as ctx:
            sr.verify_signed_bundle(
                tampered, pub, expected_board="ufi001c", device_schema=6, min_epoch=200
            )
        self.assertEqual(ctx.exception.code, "integrity")
        with self.assertRaises(sr.ReleaseError) as ctx:
            sr.verify_signed_bundle(
                bundle, other_pub, expected_board="ufi001c", device_schema=6, min_epoch=200
            )
        self.assertEqual(ctx.exception.code, "signature")

    def test_rollback_and_schema_mismatch_rejected(self) -> None:
        seed = os.urandom(32)
        pub = sr.ed25519_public_key(seed)
        payloads = _dummy_payloads(1)
        manifest = sr.build_manifest(
            board="ufi003-v02",
            epoch=199,
            schema_min=6,
            schema_max=6,
            source_sha256="d" * 64,
            payloads=payloads,
            fmt=1,
        )
        bundle = sr.pack_signed_bundle(manifest, seed, payloads)
        with self.assertRaises(sr.ReleaseError) as ctx:
            sr.verify_signed_bundle(
                bundle, pub, expected_board="ufi003-v02", device_schema=6, min_epoch=200
            )
        self.assertEqual(ctx.exception.code, "rollback")
        with self.assertRaises(sr.ReleaseError) as ctx:
            sr.verify_signed_bundle(
                bundle, pub, expected_board="ufi003-v02", device_schema=7, min_epoch=100
            )
        self.assertEqual(ctx.exception.code, "schema")

    def test_write_release_metadata(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            compat = sr.write_release_metadata(
                Path(tmp),
                [("rustsimhub-ufi003-v02.rsh", b"abc"), ("rustsimhub-ufi001c.rsh", b"def")],
                min_epoch=200,
            )
            self.assertFalse(compat["release_ready"])
            self.assertTrue((Path(tmp) / "SHA256SUMS").is_file())
            self.assertTrue((Path(tmp) / "compatibility-manifest.json").is_file())


if __name__ == "__main__":
    unittest.main()
