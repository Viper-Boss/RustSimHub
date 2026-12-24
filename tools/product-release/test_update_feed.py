#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""The feed uses a public test key; the device's Rust test reads the same fixture."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

import update_feed as feed

SEED = bytes([11]) * 32
FIXTURE = Path(__file__).with_name('fixtures') / 'update-feed.hex'


class UpdateFeedTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.files = [self.package(board, 210) for board in ('ufi003-v02', 'ufi001c')]

    def package(self, board, epoch, seed=SEED, name=None):
        manifest = json.dumps({'board': board, 'epoch': epoch}, separators=(',', ':')).encode()
        key, message = self.root / 'key', self.root / 'message'
        key.write_bytes(bytes.fromhex('302e020100300506032b657004220420') + seed)
        message.write_bytes(feed.MANIFEST_DOMAIN + manifest)
        signature = subprocess.run(['openssl', 'pkeyutl', '-sign', '-rawin', '-inkey', key, '-keyform', 'DER',
                                    '-in', message], check=True, capture_output=True).stdout
        path = self.root / (name or f'rustsimhub-{board}-{epoch}.rshapp')
        path.write_bytes(b'RSHAPP01' + len(manifest).to_bytes(4, 'big') + manifest + signature + bytes(300000))
        return path

    def test_matches_the_fixture_that_the_device_reads(self):
        built = feed.build('beta', 'test-210', SEED, self.files, 1800000000)
        self.assertEqual(built.hex(), FIXTURE.read_text().strip())
        self.assertEqual(built, feed.build('beta', 'test-210', SEED, self.files[::-1], 1800000000))
        self.assertLess(len(built), 4096)

    def test_refuses_packages_that_devices_would_refuse(self):
        def refused(message, files, **change):
            options = {'channel': 'beta', 'tag': 'test-210', 'seed': SEED, 'files': files} | change
            with self.assertRaisesRegex(ValueError, message):
                feed.build(**options)
        refused('another key', self.files, seed=bytes([12]) * 32)
        refused('32-byte', self.files, seed=b'x')
        refused('one package', [*self.files, self.package('ufi001c', 211)])
        refused('does not match', [self.package('ufi001c', 211, name='rustsimhub-ufi003-v02-211.rshapp')])
        refused('unexpected', [self.package('ufi001c', 211, name='TEST-ONLY.rshapp')])
        refused('invalid release', self.files, tag='../x')
        refused('invalid release', self.files, channel='nightly')
        refused('invalid release', [])


if __name__ == '__main__':
    unittest.main()
