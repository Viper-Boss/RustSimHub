#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Repeat the same five local functional fixtures in two pinned clean trees."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import subprocess
import time

BASELINE = "47b6c1d5ba014b348635ff22c7489fb8cac6ea9d"
CANDIDATE = "2285f2546684f90e8fd0f7de499af39a7835d626"
SCENARIOS = {
    "idle_console": "workspace-state",
    "sms": "sms-management",
    "call": "call-test",
    "forwarding": "forwarding",
    "remote_console": "nkn-product",
}


def check(tree, revision):
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=tree, timeout=10).strip()
    if git("rev-parse", "HEAD") != revision.encode() or git("status", "--porcelain"):
        raise ValueError("clean fixed revision required")
    return {name: hashlib.sha256((tree / f"tools/test-web-{test}.mjs").read_bytes()).hexdigest()
            for name, test in SCENARIOS.items()}


def run(old, new):
    trees = [(old, BASELINE), (new, CANDIDATE)]
    hashes = check(*trees[0])
    if hashes != check(*trees[1]):
        raise ValueError("workload source differs")
    measured = {}
    for name, test in SCENARIOS.items():
        samples = {BASELINE: [], CANDIDATE: []}
        for index in range(4):
            for tree, revision in (trees if index % 2 == 0 else reversed(trees)):
                start = time.monotonic()
                subprocess.run(["node", f"tools/test-web-{test}.mjs"], cwd=tree,
                               timeout=20, check=True, stdin=subprocess.DEVNULL,
                               stdout=subprocess.DEVNULL)
                if index:
                    samples[revision].append(round(1000 * (time.monotonic() - start), 1))
        measured[name] = {"sha256": hashes[name], "elapsed_ms": samples}
    if any(check(*item) != hashes for item in trees):
        raise ValueError("source changed during measurement")
    return dict(os=platform.system(), arch=platform.machine(), python=platform.python_version(),
                node=subprocess.check_output(["node", "-v"], text=True, timeout=5).strip(),
                includes_startup=True, synthetic=True, device_measured=False, results=measured)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    args = parser.parse_args()
    print(json.dumps(run(args.baseline, args.candidate), indent=2))
