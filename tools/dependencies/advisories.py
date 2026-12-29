#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Screen pinned versions against local OSV exports. Never infer exploitability."""
import hashlib
import json
import re
from zipfile import ZipFile


def version(raw):
    # SemVer precedence ignores build metadata, including Go's +incompatible.
    m = re.fullmatch(r"v?([0-9]+(?:\.[0-9]+){0,2})(?:-([a-zA-Z0-9.-]+))?(?:\+[a-zA-Z0-9.-]+)?", raw)
    if not m:
        raise ValueError("unsupported version")
    parts = list(map(int, m[1].split(".")))
    suffix = tuple((0, int(k)) if k.isdecimal() else (1, k)
                   for k in m[2].split(".")) if m[2] else ()
    return (*parts, *([0] * (3 - len(parts))), not suffix, suffix)


def interval(events, target):
    active = False
    if not events:
        raise ValueError("missing OSV events")
    previous = None
    for event in events:
        (kind, raw), = event.items()
        boundary = version(raw)
        if previous is not None and boundary < previous:
            raise ValueError("unordered OSV events")
        previous = boundary
        if kind == "introduced" and not active:
            if raw != "0" and target < boundary:
                return False
            active = True
        elif active and kind in ("fixed", "last_affected", "limit"):
            if target < boundary or (kind == "last_affected" and target == boundary):
                return True
            active = False
        else:
            raise ValueError("invalid OSV event")
    return active


def affected(row, raw):
    if raw in row.get("versions", []) or raw.removeprefix("v") in row.get("versions", []):
        return "match"
    unknown = False
    for r in row.get("ranges", []):
        if r["type"] != "SEMVER":
            unknown = True
            continue
        try:
            if interval(r["events"], version(raw)):
                return "match"
        except ValueError:
            unknown = True
    if unknown or not (row.get("ranges") or row.get("versions")):
        return "review"
    return None


def screen(archive, ecosystem, targets):
    seen, last, hits = set(), "", set()
    relevant = 0
    with ZipFile(archive) as z:
        if sum(f.file_size for f in z.infolist()) > 512 * 1024**2:
            raise ValueError("oversized OSV database")
        for member in z.infolist():
            entry = json.loads(z.read(member))
            key = entry["id"]
            if key in seen or not re.fullmatch("[A-Za-z0-9._-]+", key):
                raise ValueError("invalid or duplicate advisory")
            seen.add(key)
            last = max(last, entry["modified"])
            if entry.get("withdrawn"):
                continue
            for row in entry.get("affected", []):
                pkg = row.get("package", {})
                if pkg.get("ecosystem") != ecosystem:
                    continue
                relevant += 1
                name = pkg["name"]
                for raw in targets.get(name, ()):
                    result = affected(row, raw)
                    if result:
                        hits.add((name, raw, key, result))
    if not seen or not last or not relevant:
        raise ValueError("empty or mismatched OSV database")
    return dict(sha256=hashlib.sha256(archive.read_bytes()).hexdigest(), records=len(seen),
                last_modified=last, findings=sorted(hits))
