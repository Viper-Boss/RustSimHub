#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Maintainer side: build, sign and self-check a release folder; render the limits page.

Runs offline. It never uploads, tags or publishes, and never copies the seed.
"""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path[:0] = [str(HERE), str(ROOT / 'tools/release-audit')]
import public  # noqa: E402
import rustsimhub_release as release  # noqa: E402

LIMITS = HERE / 'limits.json'
PAGE = ROOT / 'docs/release/known-limitations.md'
PKCS8 = bytes.fromhex('302e020100300506032b657004220420')
SPKI = bytes.fromhex('302a300506032b6570032100')


def limits():
    return release.check_limits(release.strict_json(LIMITS.read_bytes(), 'manifest'))


def asset(directory, spec):
    """name:role[:board[:GB,GB]]"""
    name, role, board, storage = (spec.split(':') + ['', '', ''])[:4]
    path = Path(directory) / name
    size, digest = release.digest(path, release.MAX_ASSET)
    # Archives stay opaque to this scan; file names and loose documents do not.
    public.inspect(name, release.read(path, size) if role == 'document' and size <= 16 << 20
                   else b'')
    return {'name': name, 'role': role, 'boards': [board] if board else [],
            'storage_gb': [int(v) for v in storage.split(',')] if storage else [],
            'bytes': size, 'sha256': digest}


def openssl(*arguments, **options):
    done = subprocess.run(['openssl', *arguments], capture_output=True, timeout=30, check=False,
                          **options)
    if done.returncode:
        raise ValueError('openssl refused ' + arguments[0])
    return done.stdout


def signer(seed_path):
    """The seed reaches OpenSSL through a pipe and is never written elsewhere."""
    info = os.lstat(seed_path)
    if info.st_mode & 0o077:
        raise ValueError('seed must be readable by its owner only')
    der = PKCS8 + release.read(seed_path, 32)
    if len(der) != 48:
        raise ValueError('seed must be 32 bytes')
    key = openssl('pkey', '-inform', 'DER', '-in', '/dev/stdin', '-pubout', '-outform', 'DER',
                  input=der)
    if not key.startswith(SPKI) or len(key) != 44:
        raise ValueError('unexpected public key')

    def sign(message):
        with tempfile.NamedTemporaryFile() as file:
            file.write(message)
            file.flush()
            return openssl('pkeyutl', '-sign', '-keyform', 'DER', '-inkey', '/dev/stdin', '-rawin',
                           '-in', file.name, input=der)
    return key[12:], sign


def write_new(path, data):
    with open(path, 'xb') as file:
        file.write(data)
        file.flush()
        os.fsync(file.fileno())


def make(directory, version, channel, source, specs, seed, app_key=None):
    directory = Path(directory)
    value = release.check_manifest({
        'format': 1, 'kind': 'rustsimhub-release', 'version': version, 'channel': channel,
        'source_commit': source, 'assets': [asset(directory, spec) for spec in specs],
        'limits': limits()})
    raw = json.dumps(value, ensure_ascii=False, indent=1).encode() + b'\n'
    key, sign = signer(seed)
    signature = sign(release.DOMAIN + raw)
    targets = [directory / release.MANIFEST, directory / release.SIGNATURE]
    if any(path.exists() or path.is_symlink() for path in targets):
        raise ValueError('release.json or release.sig already exists')
    made = []
    try:
        for path, data in zip(targets, (raw, signature)):
            write_new(path, data)
            made.append(path)
        # The same check a user runs. A folder that fails it is not left signed.
        release.verify(directory, key, app_key or key)
    except BaseException:
        for path in made:
            path.unlink()
        raise
    return key


def page():
    names = release.BOARDS
    actions = {'install': ('初装', 'install'), 'upgrade': ('升级', 'upgrade'),
               'recover': ('恢复', 'recover')}
    out = ['# 已知限制 · Known limitations', '',
           '本页由 `tools/release/limits.json` 生成，同样的内容会写进签名的发行清单。',
           '标 ● 的条目解决前只能发布预览版。　[中文](#中文)　·　[English](#english)', '',
           'Generated from `tools/release/limits.json`; the same text goes into every signed '
           'release manifest. Only preview releases are possible while any ● item is open.', '']
    for title, lang, head in (('中文', 'zh', '| | 限制 | 板型 | 涉及操作 |'),
                              ('English', 'en', '| | Limitation | Boards | Applies to |')):
        out += ['## ' + title, '', head, '| :---: | --- | --- | --- |']
        for row in limits():
            applies = [actions[a][lang == 'en'] for a in row['actions']] or [('全部', 'all')[
                lang == 'en']]
            out.append(f'| {"●" if row["blocks_stable"] else ""} | {row[lang]} | '
                       f'{", ".join(names[b] for b in row["boards"])} | {", ".join(applies)} |')
        out.append('')
    return '\n'.join(out)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    sign = sub.add_parser('sign')
    sign.add_argument('directory', type=Path)
    sign.add_argument('--version', required=True)
    sign.add_argument('--channel', choices=release.CHANNELS, required=True)
    sign.add_argument('--source-commit', required=True)
    sign.add_argument('--asset', action='append', required=True,
                      help='NAME:ROLE[:BOARD:GB[,GB]], roles ' + ', '.join(release.ROLES))
    sign.add_argument('--seed', type=Path, required=True, help='private 32-byte release seed')
    sign.add_argument('--app-key', help='application public key, if it differs')
    docs = sub.add_parser('limits-page')
    docs.add_argument('--check', action='store_true')
    args = parser.parse_args()
    if args.command == 'limits-page':
        if args.check:
            if PAGE.read_text(encoding='utf-8') != page():
                sys.exit('known-limitations.md is out of date; run make_release.py limits-page')
        else:
            PAGE.write_text(page(), encoding='utf-8')
        return
    try:
        key = make(args.directory, args.version, args.channel, args.source_commit, args.asset,
                   args.seed, release.public_key(args.app_key) if args.app_key else None)
    except release.Refused as error:
        sys.exit(error.text('en'))
    except (ValueError, OSError, subprocess.TimeoutExpired) as error:
        sys.exit('refused: ' + (re.sub(r'\s+', ' ', str(error)) or type(error).__name__))
    print(json.dumps({'signed': True, 'self_check': True, 'published': False,
                      'public_key': key.hex()}))


if __name__ == '__main__':
    main()
