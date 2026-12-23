#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Sign the small feed that lets devices find a release without GitHub.

Run this offline after both boards are packaged, with the same key, and publish
rustsimhub-update.feed beside the packages. The first device that reads it
stores it on the BitTorrent DHT (BEP 44) and every later one keeps it alive.
The feed only describes packages: each package still carries its own signature.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile
import time

PIECE = 256 << 10
NAME = 'rustsimhub-update.feed'
PACKAGE = re.compile(r'rustsimhub-(ufi003-v02|ufi001c)-([1-9][0-9]{0,14})\.rshapp')
MAX_BUNDLE = 12 + 8192 + 64 + 24 * 1024 * 1024
MANIFEST_DOMAIN = b'RustSimHub.AppManifest.v1\0'


def bencode(value):
    if isinstance(value, int):
        return b'i%de' % value
    if isinstance(value, str):
        value = value.encode('ascii')
    if isinstance(value, bytes):
        return b'%d:%s' % (len(value), value)
    if isinstance(value, list):
        return b'l' + b''.join(map(bencode, value)) + b'e'
    return b'd' + b''.join(bencode(k) + bencode(v) for k, v in sorted(value.items())) + b'e'


def info_hash(name, data):
    """The canonical torrent every holder of the package derives from the file."""
    pieces = b''.join(hashlib.sha1(data[i:i + PIECE]).digest() for i in range(0, len(data), PIECE))
    return hashlib.sha1(bencode({'length': len(data), 'name': name, 'piece length': PIECE, 'pieces': pieces})).digest()


def openssl(*args):
    return subprocess.run(['openssl', *map(str, args)], check=True, timeout=60, stdin=subprocess.DEVNULL,
                          capture_output=True).stdout


def check_package(path, data, work):
    """The package must be signed by the key that is about to sign the feed."""
    named = PACKAGE.fullmatch(path.name)
    length = int.from_bytes(data[8:12], 'big')
    if not named or not data.startswith(b'RSHAPP01') or len(data) > MAX_BUNDLE or not 0 < length <= 8192:
        raise ValueError('unexpected package ' + path.name)
    manifest = data[12:12 + length]
    (work / 'manifest').write_bytes(MANIFEST_DOMAIN + manifest)
    (work / 'manifest.sig').write_bytes(data[12 + length:76 + length])
    try:
        openssl('pkeyutl', '-verify', '-rawin', '-pubin', '-inkey', work / 'public', '-keyform', 'DER',
                '-sigfile', work / 'manifest.sig', '-in', work / 'manifest')
    except subprocess.CalledProcessError:
        raise ValueError('package was signed with another key: ' + path.name) from None
    value = json.loads(manifest)
    if (value['board'], str(value['epoch'])) != named.groups():
        raise ValueError('package name does not match its contents: ' + path.name)


def build(channel, tag, seed, files, sequence=None):
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._+-]{0,95}', tag) or channel not in ('stable', 'beta') or not files:
        raise ValueError('invalid release')
    if len(seed) != 32:
        raise ValueError('the 32-byte release seed is required')
    with tempfile.TemporaryDirectory(prefix='update-feed-') as directory:
        work = Path(directory)
        key = work / 'key.der'
        key.touch(mode=0o600)
        key.write_bytes(bytes.fromhex('302e020100300506032b657004220420') + seed)
        public = openssl('pkey', '-in', key, '-inform', 'DER', '-pubout', '-outform', 'DER')
        (work / 'public').write_bytes(public)
        entries = []
        for path in sorted(map(Path, files)):
            data = path.read_bytes()
            check_package(path, data, work)
            entries.append({'n': path.name, 'l': len(data), 's': hashlib.sha256(data).digest(),
                            'h': info_hash(path.name, data)})
        if len({entry['n'].rsplit('-', 1)[0] for entry in entries}) != len(entries):
            raise ValueError('one package for each board is allowed')
        value = bencode({'t': tag, 'p': int(channel == 'beta'), 'f': entries})
        if len(value) > 1000:
            raise ValueError('the DHT cannot carry this many packages')
        salt = 'rustsimhub/' + channel
        sequence = int(time.time()) if sequence is None else sequence
        (work / 'message').write_bytes(b'4:salt' + bencode(salt) + b'3:seqi%de1:v' % sequence + value)
        signature = openssl('pkeyutl', '-sign', '-rawin', '-inkey', key, '-keyform', 'DER', '-in', work / 'message')
        return bencode({'k': public[-32:], 'salt': salt, 'seq': sequence, 'sig': signature, 'v': value})


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--channel', required=True, choices=('stable', 'beta'), help='beta for a GitHub pre-release')
    parser.add_argument('--tag', required=True, help='exact GitHub release tag')
    parser.add_argument('--seed', required=True, type=Path, help='release key used for the packages (offline only)')
    parser.add_argument('--output', required=True, type=Path, help='directory for ' + NAME)
    parser.add_argument('files', nargs='+', type=Path)
    args = parser.parse_args()
    feed = build(args.channel, args.tag, args.seed.read_bytes(), args.files)
    target = args.output / NAME
    with target.open('xb') as output:
        output.write(feed)
    print(target)


if __name__ == '__main__':
    main()
