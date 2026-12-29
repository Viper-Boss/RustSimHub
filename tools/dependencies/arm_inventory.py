#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Reproduce a public lock inventory without embedding local paths or using the network."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[2]
REPORT = ROOT / "docs/dependencies/arm64-inventory.json"


def digest(path):
    return hashlib.sha256((ROOT / path).read_bytes()).hexdigest()


def rust(manifest, inputs, rows):
    lock = Path(manifest).with_name("Cargo.lock")
    inputs[lock.as_posix()] = digest(lock)
    pinned = {(p["name"], p["version"], p.get("source")): p.get("checksum")
              for p in tomllib.loads((ROOT / lock).read_text("utf-8"))["package"]}
    output = subprocess.check_output([
        "cargo", "metadata", "--locked", "--offline", "--format-version", "1",
        "--filter-platform", "aarch64-unknown-linux-gnu", "--manifest-path", manifest,
    ], cwd=ROOT)
    for p in json.loads(output)["packages"]:
        key = p["name"], p["version"], p["source"]
        checksum = pinned[key]
        if not p["license"] or (p["source"] and
                (p["source"] != "registry+https://github.com/rust-lang/crates.io-index"
                 or not checksum)):
            raise ValueError("missing license, digest or unsupported source")
        entry = [*key[:2], p["license"], checksum or "workspace"]
        if rows.setdefault(key, entry) != entry:
            raise ValueError("inconsistent package metadata")


def go(module, inputs):
    inputs[module] = digest(module)
    lock = Path(module).with_suffix(".sum")
    hashes = {}
    if (ROOT / lock).exists():
        inputs[lock.as_posix()] = digest(lock)
        for row in (ROOT / lock).read_text("utf-8").splitlines():
            name, version, value = row.split()
            hashes[name, version] = value
    obj = json.loads(subprocess.check_output(["go", "mod", "edit", "-json"],
                     cwd=(ROOT / module).parent, env=go_env()))
    rows = []
    local = {r["Old"]["Path"]: r["New"]["Path"] for r in obj.get("Replace") or []}
    for dep in obj.get("Require") or []:
        key = dep["Path"], dep["Version"]
        if key[0] in local:
            if not local[key[0]].startswith("./") or ".." in Path(local[key[0]]).parts:
                raise ValueError("unexpected local module reference")
            source = local[key[0]]
        else:
            source = hashes[key]
        rows.append([*key, source])
    return sorted(rows)


def go_env():
    import os
    return dict(os.environ, GOPROXY="off", GOSUMDB="off", GOWORK="off", GOTOOLCHAIN="local")


def build():
    inputs, rows = {}, {}
    for path in ("Cargo.toml", "native/audio-alsa/Cargo.toml"):
        rust(path, inputs, rows)
    modules = {path: go(path, inputs) for path in (
        "tools/go.mod", "tools/nkn-engine/go.mod", "tools/nkn-usage-checkin/go.mod",
        "tools/nas-adapter/go.mod")}
    for path in ("docs/nkn/managed-programs-NOTICES.txt", "licenses/Opus-COPYING.txt", "LICENSE"):
        inputs[path] = digest(path)
    return {"schema": 1, "inputs_sha256": inputs,
            "scope": "ARM64 Cargo default metadata and Go declarations, not binary linkage or advisory approval",
            "rust_columns": ["crate", "version", "declared_license", "crates.io_sha256_or_workspace"],
            "rust": sorted(rows.values()), "go_columns": ["module", "version", "go_sum_or_local"],
            "go": modules}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    data = build()
    encoded = json.dumps(data, sort_keys=True, indent=2).encode() + b"\n"
    if args.write:
        REPORT.write_bytes(encoded)
    elif REPORT.read_bytes() != encoded:
        raise SystemExit("ARM dependency inventory changed")
    print("Rust", len(data["rust"]), "Go", len({tuple(r) for g in data["go"].values() for r in g}))
