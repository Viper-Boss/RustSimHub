# SPDX-License-Identifier: AGPL-3.0-only
"""Prepare locally built ARM programs for unsigned, non-bootable composition tests."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'tools'))
from arm_build_manifest import (COMPONENTS, PROGRAMS, contracts, elf, metadata, regular,
                                require, sha, unique, verify_source, versions)

NOTICE = 'Opus-COPYING.txt'
BINARIES = (*PROGRAMS, 'rustsimhub-audio-alsa')
FILES = (*BINARIES, NOTICE)


def inventory(folder):
    hashes = {}
    for name in FILES:
        data = regular(folder / name)
        if name == NOTICE:
            require(data == regular(ROOT / 'licenses' / NOTICE), 'Opus notice mismatch')
        else:
            elf(data)
        hashes[name] = sha(data)
    return hashes


def check(folder, revision, archive):
    build = json.loads(regular(folder / 'build.json', 8192), object_pairs_hook=unique)
    require(set(build) == {'target', 'revision', 'development_fixtures', 'artifact_sha256',
                           'source_archive_sha256', 'database_schema', 'offline_only'}
            and build['offline_only'] is True and build['revision'] == revision
            and build['development_fixtures'] is False
            and build['target'] == 'aarch64-unknown-linux-gnu'
            and type(build['database_schema']) is int and 0 <= build['database_schema'] < 2**32,
            'expected same-revision offline profile')
    verify_source(archive, ROOT, revision, build['source_archive_sha256'])
    require({p.name for p in folder.iterdir()} == {*FILES, 'build.json'}
            and inventory(folder) == build['artifact_sha256'], 'profile inventory mismatch')
    return build


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('folder', type=Path)
    parser.add_argument('archive', type=Path)
    parser.add_argument('--sysroot', type=Path, default=Path('/usr/aarch64-linux-gnu'))
    args = parser.parse_args()
    require(os.geteuid() != 0, 'run build-info probes as an unprivileged build user')
    folder = args.folder.resolve(strict=True)
    require({p.name for p in folder.iterdir()} == set(FILES), 'expected clean input directory')
    revision = subprocess.check_output(['git', '-C', ROOT, 'rev-parse', 'HEAD'], text=True).strip()
    source = sha(regular(args.archive, 64 * 1024**2))
    verify_source(args.archive, ROOT, revision, source)
    hashes = inventory(folder)
    for name in BINARIES:
        versions(folder / name)
    runner = ['qemu-aarch64', '-L', str(args.sysroot)]
    schema, _ = contracts({name: metadata(folder / ('rustsimhub-' + name), runner)
                           for name in COMPONENTS}, source)
    require(inventory(folder) == hashes, 'inputs changed during probes')
    build = dict(offline_only=True, target='aarch64-unknown-linux-gnu', revision=revision,
                 database_schema=schema, development_fixtures=False, artifact_sha256=hashes,
                 source_archive_sha256=source)
    with (folder / 'build.json').open('x') as output:
        json.dump(build, output, sort_keys=True, indent=2)
        output.write('\n')


if __name__ == '__main__':
    main()
