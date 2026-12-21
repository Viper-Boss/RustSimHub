#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline release packaging through the board-specific Rust updater.

The updater is the authority for the RSHAPP01 format, Ed25519, schema, payload
and ELF checks. Obtain both updater programs from the reviewed source build.
This program never calls installer, activation or device admission commands.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile

BOARDS = ("ufi003-v02", "ufi001c")
MAX_BUNDLE = 12 + 8192 + 64 + 24 * 1024 * 1024


def run(updater, *arguments):
    process = subprocess.run([str(updater), *map(str, arguments)], capture_output=True,
                             timeout=60, check=False)
    if process.returncode:
        raise ValueError("updater rejected " + str(arguments[0]))
    return process.stdout


def verified_manifest(updater, public, bundle, board, floor, schema):
    preview = json.loads(run(updater, "verify-app-file", public, bundle))
    with bundle.open("rb") as stream:
        if stream.read(8) != b"RSHAPP01":
            raise ValueError("unexpected package header")
        length = struct.unpack(">I", stream.read(4))[0]
        if not 0 < length <= 8192:
            raise ValueError("unexpected manifest length")
        raw = stream.read(length)
    manifest = json.loads(raw)
    if (preview.get("verified") is not True
            or preview.get("manifest_sha256") != hashlib.sha256(raw).hexdigest()
            or manifest["board"] != board
            or manifest["arch"] != "aarch64-linux"
            or manifest["epoch"] != preview["epoch"]
            or manifest["epoch"] <= floor
            or not manifest["schema_min"] <= schema <= manifest["schema_max"]):
        raise ValueError("package does not match the requested board, floor or schema")
    return manifest


def build(*, updater, opposite_updater, board, source, epoch, floor, schema,
          payloads, output, test_key, seed=None, public=None, format=2):
    if (board not in BOARDS or format not in (1, 2) or epoch <= floor
            or floor < 0 or schema < 0 or not re.fullmatch("[0-9a-f]{64}", source)):
        raise ValueError("invalid release inputs")
    if test_key and (seed is not None or public is not None):
        raise ValueError("test keys and maintenance keys are mutually exclusive")
    if not test_key and (seed is None or public is None):
        raise ValueError("maintenance mode requires both key files")
    output = Path(output).resolve()
    payloads = Path(payloads).resolve(strict=True)
    updater = Path(updater).resolve(strict=True)
    opposite_updater = Path(opposite_updater).resolve(strict=True)
    if updater == opposite_updater:
        raise ValueError("distinct board-specific updaters are required")
    for tool in (updater, opposite_updater):
        info = json.loads(run(tool, "--build-info"))
        if (info.get("database_schema") != schema
                or info.get("source_archive_sha256") != source
                or format not in info.get("signed_application_formats", [])):
            raise ValueError("updater is not from the requested source/schema/format")
    if output.exists():
        raise FileExistsError("use a new output directory")
    with tempfile.TemporaryDirectory(prefix="rsh-release-") as temporary:
        temp = Path(temporary)
        package = temp / "package"
        package.mkdir(mode=0o700)
        if test_key:
            run(updater, "keygen", temp)
            seed, public = temp / "release.seed", temp / "release.public"
        else:
            seed = Path(seed).resolve(strict=True)
            public = Path(public).resolve(strict=True)
        command = "make" if format == 1 else "make-forwarding"
        run(updater, command, seed, source, epoch, payloads, package)
        name = ("TEST-ONLY-" if test_key else "") + f"rustsimhub-{board}-{epoch}.rshapp"
        bundle = temp / name
        run(updater, "pack-application", public, package, bundle)
        if bundle.stat().st_size > MAX_BUNDLE:
            raise ValueError("bundle size exceeds updater limit")
        manifest = verified_manifest(updater, public, bundle, board, floor, schema)
        if manifest["source_sha256"] != source or manifest["epoch"] != epoch:
            raise ValueError("signed manifest differs from requested release")
        # The second tool must be responsive and reject this newly generated
        # package. A crashed binary is not evidence of opposite-board rejection.
        rejected = subprocess.run([str(opposite_updater), "verify-app-file",
                                   str(public), str(bundle)], capture_output=True,
                                  timeout=60, check=False)
        if rejected.returncode <= 0 or b"Board" not in rejected.stderr:
            raise ValueError("opposite updater did not reject the board")
        digest = hashlib.sha256(bundle.read_bytes()).hexdigest()
        metadata = {
            "board": board, "arch": manifest["arch"], "epoch": epoch,
            "schema_min": manifest["schema_min"], "schema_max": manifest["schema_max"],
            "source_sha256": source, "test_key": test_key,
            "offline_admission_checks": True, "release_ready": False,
            "upgrade_order": ["nas", "sticks"],
            "artifacts": [{"name": name, "bytes": bundle.stat().st_size, "sha256": digest}],
        }
        # Only a newly created directory may be populated. Partial output is
        # never labelled ready and no existing artifact is overwritten.
        output.mkdir(mode=0o700)
        try:
            shutil.copyfile(bundle, output / name)
            (output / "SHA256SUMS").write_text(f"{digest}  {name}\n", encoding="utf-8")
            if test_key:
                shutil.copyfile(public, output / "TEST-ONLY-release.public")
            (output / "compatibility-manifest.json").write_text(
                json.dumps(metadata, indent=2) + "\n", encoding="utf-8")
        except Exception:
            for child in output.iterdir():
                child.unlink()
            output.rmdir()
            raise
        return metadata


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--updater", required=True, type=Path)
    parser.add_argument("--opposite-updater", required=True, type=Path)
    parser.add_argument("--board", choices=BOARDS, required=True)
    parser.add_argument("--source", required=True, help="source archive SHA-256")
    parser.add_argument("--epoch", type=int, required=True)
    parser.add_argument("--floor", type=int, required=True, help="expected device anti-rollback floor")
    parser.add_argument("--schema", type=int, required=True)
    parser.add_argument("--payloads", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--format", choices=(1, 2), type=int, default=2)
    key = parser.add_mutually_exclusive_group(required=True)
    key.add_argument("--test-key", action="store_true")
    key.add_argument("--seed", type=Path, help="explicit maintenance key (offline only)")
    parser.add_argument("--public", type=Path)
    try:
        metadata = build(**vars(parser.parse_args()))
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Offline release refused: {error}\n")
    print(json.dumps(metadata, sort_keys=True))


if __name__ == "__main__":
    os.umask(0o077)
    main()
