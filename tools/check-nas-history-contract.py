#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Compare the fixed NAS release's schema with the Rust history projection.

Only a pinned Git blob and the checked-in Rust source are read. No database
path, private snapshot, network access, migration or recovery is involved.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import sqlite3
import subprocess

REVISION = "3e338be0ca5852db2f4e83a1c1522e7a48924fe0"
SCHEMA = "internal/platform/database/schema.sql"
DIGEST = "fbd232e5d137f7bc14e9a25ef0fbf9dead1603cb4192dbdb2ff216390e1ef17b"
HISTORY = Path(__file__).resolve().parents[1] / "crates/compat/src/history.rs"


def projection():
    rust = HISTORY.read_text(encoding="utf-8")
    block = rust.split("const CONTRACTS: &[Contract] = &[", 1)[1].split("\n];", 1)[0]
    columns = {}
    for name, keys, fields in re.findall(
        r'Contract\s*\{\s*table:\s*"(\w+)",\s*keys:\s*&\[([^\]]+)\],'
        r'\s*columns:\s*&\[([^\]]+)\],\s*\}', block
    ):
        names = re.findall(r'"(\w+)"', fields)
        if name in columns or not names or len(names) != len(set(names)):
            raise ValueError("duplicate table or ambiguous projection")
        if not set(re.findall(r'"(\w+)"', keys)).issubset(names):
            raise ValueError("unmapped primary key")
        columns[name] = set(names)
    if len(columns) != 10 or block.count("Contract {") != len(columns):
        raise ValueError("review changed Rust history contracts")
    return columns


def compare(schema):
    if hashlib.sha256(schema).hexdigest() != DIGEST:
        raise ValueError("unexpected schema bytes")
    expected = projection()
    db = sqlite3.connect(":memory:")
    try:
        db.executescript(schema.decode("utf-8"))
        tables = {t for t, in db.execute(
            "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT GLOB 'sqlite_*'"
        )}
        missing, extra = {}, {}
        for name, columns in expected.items():
            present = {c for c, in db.execute("SELECT name FROM pragma_table_info(?)", (name,))}
            if columns - present:
                missing[name] = sorted(columns - present)
            if present - columns:
                extra[name] = sorted(present - columns)
        return dict(nas_revision=REVISION, schema_sha256=DIGEST, projected_tables=len(expected),
                    projected_columns=sum(map(len, expected.values())), missing=missing, unmapped=extra,
                    other_tables=len(tables - expected.keys() - {"modemdeck_admin_credentials"}),
                    authorizes_import=False)
    finally:
        db.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("nas_checkout", type=Path)
    args = parser.parse_args()
    schema = subprocess.check_output(
        ["git", "-C", str(args.nas_checkout), "--no-replace-objects", "--no-lazy-fetch",
         "cat-file", "blob", REVISION + ":" + SCHEMA], timeout=10)
    report = compare(schema)
    print(json.dumps(report, sort_keys=True, indent=2))
    # Successful comparison is distinct from the production preflight verdict.
    return int(bool(report["missing"]))


if __name__ == "__main__":
    raise SystemExit(main())
