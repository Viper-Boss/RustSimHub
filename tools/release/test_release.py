#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Isolated release checks: temporary keys, synthetic packages and disk images."""
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import zlib

import make_release as maker
import rustsimhub_release as rr

SOURCE = 'a' * 40
PARTS = [('modem', 8), ('sbl1', 8), ('rpm', 8), ('tz', 8), ('aboot', 8), ('modemst1', 8),
         ('modemst2', 8), ('fsg', 8), ('persist', 8), ('boot', 16), ('system', 64),
         ('userdata', 64)]


def application(sign, board='ufi003-v02', epoch=207, **changes):
    files = [(name, (name * 9).encode()) for name in rr.FORMAT_FILES[2]]
    value = {'format': 2, 'kind': 'application', 'board': board, 'arch': 'aarch64-linux',
             'epoch': epoch, 'schema_min': 6, 'schema_max': 6, 'source_sha256': 'b' * 64,
             'development_fixtures': False,
             'files': [{'name': n, 'bytes': len(d), 'sha256': hashlib.sha256(d).hexdigest()}
                       for n, d in files], **changes}
    raw = json.dumps(value, separators=(',', ':')).encode()
    return (b'RSHAPP01' + struct.pack('>I', len(raw)) + raw + sign(rr.APP_DOMAIN + raw)
            + b''.join(data for _, data in files))


def disk(path, parts=PARTS, size=1 << 20, count=16):
    sectors, rows, at = size // 512, b'', 40
    for index, (name, length) in enumerate(parts):
        rows += (b'T' * 16 + bytes([index + 1]) * 16
                 + struct.pack('<3Q', at, at + length - 1, 0) + name.encode('utf-16-le').ljust(72, b'\0'))
        at += length
    rows = rows.ljust(count * 128, b'\0')

    def header(lba):
        blob = bytearray(92)
        blob[:8] = b'EFI PART'
        struct.pack_into('<4I4Q', blob, 8, 0x10000, 92, 0, 0, lba, sectors - lba, 34, sectors - 34)
        blob[56:72] = b'D' * 16
        struct.pack_into('<Q3I', blob, 72, 2 if lba == 1 else sectors - 33, count, 128,
                         zlib.crc32(rows))
        struct.pack_into('<I', blob, 16, zlib.crc32(blob))
        return bytes(blob).ljust(512, b'\0')

    with open(path, 'wb') as file:
        file.truncate(size)
        for offset, data in ((512, header(1)), (1024, rows), ((sectors - 33) * 512, rows),
                             (size - 512, header(sectors - 1))):
            file.seek(offset)
            file.write(data)
        at = 40
        for index, (_, length) in enumerate(parts):
            file.seek(at * 512)
            file.write(bytes([index + 1]) * (length * 512))
            at += length
    return hashlib.sha256(Path(path).read_bytes()).hexdigest() if size <= 1 << 24 else None


class Base(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.key, self.sign = self.new_key('release.seed')

    def new_key(self, name):
        seed = self.root / name
        seed.write_bytes(os.urandom(32))
        seed.chmod(0o600)
        return maker.signer(seed)

    def refused(self, code, function, *arguments, **options):
        with self.assertRaises(rr.Refused) as caught:
            function(*arguments, **options)
        self.assertEqual(caught.exception.code, code)
        for lang in ('zh', 'en'):
            self.assertNotIn('{}', caught.exception.text(lang))
        return caught.exception

    def cli(self, *arguments):
        out, error = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(error):
            code = rr.main([str(a) for a in arguments])
        return code, out.getvalue(), error.getvalue()


class SignatureTests(Base):
    def test_rfc8032_vectors(self):
        for public, message, signature in (
            ('d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a', '',
             'e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155'
             '5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b'),
            ('3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c', '72',
             '92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da'
             '085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00')):
            public, message, signature = map(bytes.fromhex, (public, message, signature))
            self.assertTrue(rr.ed25519_verify(public, message, signature))
            self.assertFalse(rr.ed25519_verify(public, message + b'x', signature))

    def test_forgeries_are_refused(self):
        for length in (1, 200):
            message = os.urandom(length)
            signature = self.sign(message)
            self.assertTrue(rr.ed25519_verify(self.key, message, signature))
            for position in (0, 31, 32, 63):
                bad = bytearray(signature)
                bad[position] ^= 1
                self.assertFalse(rr.ed25519_verify(self.key, message, bytes(bad)))
            # Same signature with S + L: accepted by lax verifiers.
            s = int.from_bytes(signature[32:], 'little') + rr.L
            self.assertFalse(rr.ed25519_verify(self.key, message,
                                               signature[:32] + s.to_bytes(32, 'little')))
            self.assertFalse(rr.ed25519_verify(self.key, message, signature[:63]))
        other, _ = self.new_key('other.seed')
        self.assertFalse(rr.ed25519_verify(other, message, signature))

    def test_low_order_and_noncanonical_points(self):
        # The identity as key and R "signs" every message with S = 0.
        one = (1).to_bytes(32, 'little')
        self.assertFalse(rr.ed25519_verify(one, b'any', one + bytes(32)))
        self.assertIsNone(rr._decode((rr.P + 1).to_bytes(32, 'little')))
        self.assertIsNone(rr._decode((1 | 1 << 255).to_bytes(32, 'little')))

    def test_key_input(self):
        path = self.root / 'key'
        path.write_bytes(self.key)
        self.assertEqual(rr.public_key(str(path)), self.key)
        self.assertEqual(rr.public_key(self.key.hex().upper()), self.key)
        path.write_bytes(self.key[:31])
        for value in (str(path), str(self.root / 'none'), 'ff' * 32):
            self.refused('key', rr.public_key, value)


class ReleaseTests(Base):
    def setUp(self):
        super().setUp()
        self.folder = self.root / 'download'
        self.folder.mkdir()
        self.files = {
            'app-003.rshapp': application(self.sign),
            'app-001.rshapp': application(self.sign, 'ufi001c'),
            'system-001.rshpack': b'pack' * 100, 'flash.zip': b'zip', 'NOTES.md': b'notes'}
        for name, data in self.files.items():
            (self.folder / name).write_bytes(data)
        self.specs = ['app-003.rshapp:application:ufi003-v02:4,8',
                      'app-001.rshapp:application:ufi001c:4',
                      'system-001.rshpack:system:ufi001c:4', 'flash.zip:flasher',
                      'NOTES.md:document']

    def make(self, **options):
        values = dict(version='207', channel='preview', source=SOURCE, specs=self.specs,
                      seed=self.root / 'release.seed')
        values.update(options)
        return maker.make(self.folder, **values)

    def resign(self, change, sign=None):
        value = json.loads((self.folder / rr.MANIFEST).read_bytes())
        change(value)
        raw = json.dumps(value).encode()
        (self.folder / rr.MANIFEST).write_bytes(raw)
        (self.folder / rr.SIGNATURE).write_bytes((sign or self.sign)(rr.DOMAIN + raw))

    def verify(self):
        return rr.verify(self.folder, self.key, self.key)

    def test_complete_release(self):
        self.assertEqual(self.make(), self.key)
        release, epochs = self.verify()
        self.assertEqual(epochs['app-003.rshapp'], 207)
        self.assertEqual(release['limits'], maker.limits())
        self.assertNotIn('release.seed', os.listdir(self.folder))
        code, out, _ = self.cli('verify', self.folder, '--key', self.key.hex())
        self.assertEqual(code, 0)
        self.assertIn('签名有效', out)
        self.assertIn('signature valid', out)
        for row in release['limits']:
            self.assertIn(row['zh'], out)
            self.assertIn(row['en'], out)

    def test_every_changed_file_is_refused(self):
        self.make()
        for name in self.files:
            path = self.folder / name
            data = path.read_bytes()
            path.write_bytes(data[:-1] + bytes([data[-1] ^ 1]))
            self.refused('digest', self.verify)
            path.write_bytes(data + b'x')
            self.refused('digest', self.verify)
            path.unlink()
            self.refused('missing', self.verify)
            path.write_bytes(data)
        self.verify()

    def test_manifest_and_signature(self):
        self.make()
        manifest, signature = self.folder / rr.MANIFEST, self.folder / rr.SIGNATURE
        raw, sig = manifest.read_bytes(), signature.read_bytes()
        manifest.write_bytes(raw.replace(b'"207"', b'"208"'))
        self.refused('signature', self.verify)
        # Not even parsed before the signature verifies.
        manifest.write_bytes(b'not json')
        self.refused('signature', self.verify)
        manifest.write_bytes(raw)
        # An application signature must not be reusable as a release signature.
        signature.write_bytes(self.sign(rr.APP_DOMAIN + raw))
        self.refused('signature', self.verify)
        other, sign = self.new_key('other.seed')
        signature.write_bytes(sign(rr.DOMAIN + raw))
        self.refused('signature', self.verify)
        signature.unlink()
        self.refused('missing', self.verify)
        signature.write_bytes(sig)
        self.verify()

    def test_unlisted_and_linked_files(self):
        self.make()
        extra = self.folder / 'setup.exe'
        extra.write_bytes(b'x')
        self.refused('unlisted', self.verify)
        extra.unlink()
        path = self.folder / 'flash.zip'
        shutil.move(path, self.root / 'elsewhere')
        path.symlink_to(self.root / 'elsewhere')
        self.refused('file', self.verify)

    def test_signed_but_invalid_manifests(self):
        self.make()
        good = (self.folder / rr.MANIFEST).read_bytes()

        def asset(**changes):
            return lambda value: value['assets'][0].update(changes)
        cases = [
            asset(name='../app-003.rshapp'), asset(name='release.json'), asset(name='A\\b.rshapp'),
            asset(name='APP-001.rshapp'), asset(bytes=True), asset(bytes=0), asset(sha256='A' * 64),
            asset(role='script'), asset(boards=[]), asset(boards=['ufi003-v02', 'ufi001c']),
            asset(boards=['other']), asset(boards=['ufi001c']), asset(storage_gb=[4, 4]),
            asset(storage_gb=[16]), asset(storage_gb=[True]), asset(extra=1),
            lambda v: v['assets'][1].update(name='APP-003.rshapp'),
            lambda v: v['assets'][2].update(boards=['ufi001c', 'ufi003-v02'], storage_gb=[4]),
            lambda v: v['assets'][2].update(storage_gb=[]),
            lambda v: v.update(format=2), lambda v: v.update(channel='beta'),
            lambda v: v.update(channel='stable'), lambda v: v.update(source_commit='main'),
            lambda v: v.update(limits=[]), lambda v: v.pop('limits'), lambda v: v.update(new=1),
            lambda v: v.pop('boards'), lambda v: v['boards'].pop(), lambda v: v['boards'].reverse(),
            lambda v: v['boards'][0].update(pcb=[]), lambda v: v['boards'][1]['storage'].pop(),
            lambda v: v['boards'][0]['functions'][0].update(status='works'),
            lambda v: v['boards'][0]['storage'][0].update(evidence=[]),
            lambda v: v['boards'][0]['storage'][0].update(evidence=['docs/../x.md']),
            lambda v: v['boards'][0]['storage'][1].update(status='unverified'),
            lambda v: v['boards'][0]['recovery'].append(v['boards'][0]['recovery'][0]),
            lambda v: v['limits'][0].update(en=''), lambda v: v['limits'][0].update(zh='a\x1b[2J')]
        for number, change in enumerate(cases):
            with self.subTest(number):
                (self.folder / rr.MANIFEST).write_bytes(good)
                self.resign(change)
                self.refused('manifest', self.verify)
        duplicate = good.replace(b'"format": 1', b'"format": 1, "format": 1', 1)
        (self.folder / rr.MANIFEST).write_bytes(duplicate)
        (self.folder / rr.SIGNATURE).write_bytes(self.sign(rr.DOMAIN + duplicate))
        self.refused('manifest', self.verify)

    def test_application_inside_a_signed_release(self):
        """A valid outer signature does not excuse a bad application package."""
        path = self.folder / 'app-003.rshapp'
        good = path.read_bytes()
        _, other = self.new_key('other.seed')
        for code, data in (
                ('signature', application(other)),
                ('application', application(self.sign, 'ufi001c')),
                ('application', application(self.sign, kind='system')),
                ('application', application(self.sign, development_fixtures=True)),
                ('application', application(self.sign, epoch=0)),
                ('application', application(self.sign, format=1)),
                ('application', good + b'x'),
                ('application', good[:-1] + b'x'),
                ('application', b'RSHAPP02' + good[8:]),
                ('application', good[:40])):
            path.write_bytes(data)
            self.refused(code, self.make)
            # Signing a folder that fails the user check leaves nothing signed.
            self.assertFalse((self.folder / rr.MANIFEST).exists())
            self.assertFalse((self.folder / rr.SIGNATURE).exists())

    def test_board_list(self):
        self.make()
        code, out, _ = self.cli('boards', self.folder, '--key', self.key.hex(), '--lang', 'en')
        self.assertEqual(code, 0)
        for board in maker.boards():
            for row in board['storage'] + board['functions'] + board['recovery']:
                self.assertIn(row['en'], out)
                self.assertNotIn(row['zh'], out)
        (self.folder / rr.SIGNATURE).write_bytes(bytes(64))
        self.assertEqual(self.cli('boards', self.folder, '--key', self.key.hex())[:2], (2, ''))

    def test_maintainer_refusals(self):
        self.refused('manifest', self.make, channel='stable')
        # Nobody ran this on an 8 GB UFI001C, so no file for it can be signed.
        self.refused('manifest', self.make, specs=self.specs[:1] + [
            'app-001.rshapp:application:ufi001c:4,8'])
        with mock.patch.object(maker, 'limits', lambda: [
                {**row, 'blocks_stable': False} for row in
                rr.check_limits(json.loads(maker.LIMITS.read_bytes()))]):
            self.make(channel='stable')
        with self.assertRaises(ValueError):
            self.make()
        for name in (rr.MANIFEST, rr.SIGNATURE):
            (self.folder / name).unlink()
        leaked = shutil.copy(self.root / 'release.seed', self.folder)
        with self.assertRaises(ValueError):
            self.make(specs=self.specs + ['release.seed:document'])
        os.unlink(leaked)
        (self.folder / 'NOTES.json').write_text('{"password":"x"}')
        with self.assertRaises(ValueError):
            self.make(specs=self.specs + ['NOTES.json:document'])
        (self.folder / 'NOTES.json').unlink()
        (self.root / 'release.seed').chmod(0o644)
        with self.assertRaises(ValueError):
            self.make()

    def test_standalone_package_without_release_directory(self):
        for board, name in [('ufi003-v02', 'app-003.rshapp'), ('ufi001c', 'app-001.rshapp')]:
            args = ['verify-app', self.folder / name, '--key', self.key.hex(), '--board', board]
            code, out, _ = self.cli(*args, '--current', 206, '--json')
            self.assertEqual(code, 0)
            report = json.loads(out)
            self.assertEqual((report['board'], report['epoch']), (board, 207))
            self.assertFalse(report['device_written'])
            self.assertNotIn('steps', report)
            self.assertEqual(self.cli(*args, '--current', 207)[0], 2)
            self.assertEqual(self.cli(*args, '--current', 208)[0], 2)

    def test_standalone_rejects_invalid_schema_source_and_current(self):
        path = self.folder / 'app-003.rshapp'
        args = ['verify-app', path, '--key', self.key.hex(), '--board', 'ufi003-v02']
        for current in (0, -1, 2 ** 64):
            self.assertEqual(self.cli(*args, '--current', current)[0], 2)
        for changes in (dict(schema_min=7), dict(schema_max=2 ** 32),
                        dict(schema_min=True), dict(source_sha256='')):
            with self.subTest(changes=changes):
                path.write_bytes(application(self.sign, **changes))
                self.assertEqual(self.cli(*args)[0], 2)

    def test_standalone_rejects_wrong_board_untrusted_key_or_modified_payload(self):
        path = self.folder / 'app-003.rshapp'
        args = ['verify-app', path, '--key', self.key.hex(), '--board', 'ufi003-v02']
        self.assertEqual(self.cli(*args[:-1], 'ufi001c')[0], 2)
        other, _ = self.new_key('other.seed')
        self.assertEqual(self.cli(*args[:3], other.hex(), *args[4:])[0], 2)
        path.write_bytes(path.read_bytes()[:-1])
        code, out, _ = self.cli(*args, '--json')
        self.assertEqual(code, 2)
        self.assertEqual(json.loads(out)['reason'], 'application')

    def test_upgrade_plan(self):
        self.make()
        args = ['upgrade', self.folder, '--key', self.key.hex(), '--storage', 4]
        code, out, _ = self.cli(*args, '--board', 'ufi003-v02', '--current', 206, '--lang', 'zh')
        self.assertEqual(code, 0)
        self.assertIn('app-003.rshapp', out)
        self.assertNotIn('app-001', out)
        self.assertNotIn('Steps', out)
        for current in (207, 208):
            code, out, error = self.cli(*args, '--board', 'ufi003-v02', '--current', current)
            self.assertEqual((code, out), (2, ''))
            self.assertIn('不高于', error)
        code, out, _ = self.cli('upgrade', self.folder, '--key', self.key.hex(), '--storage', 8,
                                '--board', 'ufi001c', '--current', 1, '--json')
        self.assertEqual(code, 2)
        self.assertEqual(json.loads(out)['reason'], 'unsupported')
        # Only the needed file has to be present, but it must be intact.
        (self.folder / 'system-001.rshpack').unlink()
        self.assertEqual(self.cli(*args, '--board', 'ufi003-v02', '--current', 1)[0], 0)
        (self.folder / 'app-003.rshapp').write_bytes(b'x')
        code, out, _ = self.cli(*args, '--board', 'ufi003-v02', '--current', 1)
        self.assertEqual((code, out), (2, ''))

    def test_install_needs_a_matching_backup(self):
        self.make()
        image = self.root / 'backup.img'
        digest = disk(image)
        args = ['install', self.folder, '--key', self.key.hex(), '--board', 'ufi001c',
                '--storage', 4, '--pcb', 'ufi001c-mb-v01', '--backup', image, '--json']
        self.assertEqual(json.loads(self.cli(*args, '--backup-sha256', digest)[1])['reason'],
                         'backup_storage')
        # Real images are close to 4 GB; the bounds have their own test.
        with mock.patch.object(rr, 'fits', lambda size, storage: True):
            code, out, _ = self.cli(*args, '--backup-sha256', digest)
            report = json.loads(out)
            self.assertEqual(code, 0)
            self.assertEqual(report['checked'], ['system-001.rshpack', 'flash.zip'])
            self.assertFalse(report['device_written'])
            self.assertTrue(all('ufi001c' in row['boards'] for row in report['limits']))
            (board,) = report['boards']
            self.assertEqual((board['id'], [row['gb'] for row in board['storage']]),
                             ('ufi001c', [4]))
            self.assertIn('factory', [row['id'] for row in board['recovery']])
            for pcb in ('UFI001C_MB_V02', 'UFI003_MB_V02', 'UFI001C', 'MSM8916', ''):
                code, out, _ = self.cli(*args, '--backup-sha256', digest, '--pcb', pcb)
                self.assertEqual((code, json.loads(out)['reason']), (2, 'revision'))
            code, out, _ = self.cli(*args, '--backup-sha256', 'f' * 64)
            self.assertEqual((code, json.loads(out)['reason']), (2, 'backup_digest'))
            digest = disk(image, [*PARTS[:-2], ('RSH_A', 64), ('RSH_B', 64)])
            code, out, _ = self.cli(*args, '--backup-sha256', digest)
            self.assertEqual((code, json.loads(out)['reason']), (2, 'installed'))

    def test_storage_bounds_equal_the_layout_planner(self):
        sys.path.insert(0, str(maker.ROOT / 'tools/system'))
        self.addCleanup(sys.path.pop, 0)
        import storage_layout
        for size in (3_499_999_999, 3_500_000_000, 3909091328, 4 << 30, (4 << 30) + 1,
                     6_999_999_999, 7_000_000_000, 8 << 30, (8 << 30) + 1):
            try:
                expected = storage_layout.capacity_profile(size)
            except storage_layout.LayoutError:
                expected = None
            self.assertEqual([v for v in rr.STORAGE if rr.fits(size, v)],
                             [expected] if expected else [])


class BackupTests(Base):
    def setUp(self):
        super().setUp()
        self.image = self.root / 'backup.img'

    def test_recovery_lists_system_partitions_only(self):
        digest = disk(self.image)
        result = rr.check_backup(self.image, digest)
        self.assertEqual([row['name'] for row in result['restorable']], ['system', 'userdata'])
        self.assertEqual(result['restorable'][0]['sha256'],
                         hashlib.sha256(bytes([11]) * (64 * 512)).hexdigest())
        self.assertTrue(set(rr.NEEDED) <= set(result['keep']))
        code, out, _ = self.cli('recover', self.image, '--sha256', digest)
        self.assertEqual(code, 0)
        self.assertIn('Never write: aboot, boot, fsg, modem, modemst1, modemst2, persist', out)
        with mock.patch.object(rr, 'BLOCK', 4096 + 512):
            self.assertEqual(rr.check_backup(self.image, digest), result)

    def test_steps_follow_the_system_in_the_backup(self):
        for layout, parts in (('stock', PARTS), ('single', [*PARTS[:-2], ('rootfs', 64),
                                                            ('NSHSTATE', 8)]),
                              ('ab', [*PARTS[:-2], ('RSH_A', 64), ('RSH_B', 64)])):
            digest = disk(self.image, parts)
            code, out, _ = self.cli('recover', self.image, '--sha256', digest)
            self.assertEqual(code, 0)
            self.assertIn(rr.LAYOUTS[layout][0], out)
            self.assertEqual('firmware-slot rollback' in out, layout == 'ab')
            # A factory backup must not be offered as a set to write back.
            self.assertEqual('Restorable system partitions' in out, layout != 'stock')
            self.assertEqual('这份备份是原厂系统' in out, layout == 'stock')
            self.assertIn('Never write: aboot, boot', out)

    def test_radio_and_boot_partitions_are_never_restorable(self):
        fixed = {'aboot', 'boot', 'sbl1', 'tz', 'rpm', 'modem', 'modemst1', 'modemst2', 'fsg',
                 'fsc', 'persist', 'cdt', 'hyp', 'sec', 'DDR', 'devinfo', 'misc', 'ssd', 'pad'}
        self.assertFalse(fixed & set(rr.RESTORABLE))
        sys.path.insert(0, str(maker.ROOT / 'tools/system'))
        self.addCleanup(sys.path.pop, 0)
        import storage_layout
        self.assertFalse(storage_layout.FIXED & set(rr.RESTORABLE))
        self.assertTrue(storage_layout.TARGET | storage_layout.STOCK | storage_layout.NATIVE
                        <= set(rr.RESTORABLE))

    def test_unusable_backups(self):
        for lost in rr.NEEDED:
            digest = disk(self.image, [p for p in PARTS if p[0] != lost])
            self.refused('backup_layout', rr.check_backup, self.image, digest)
        digest = disk(self.image, PARTS[:-2])
        self.refused('backup_layout', rr.check_backup, self.image, digest)
        digest = disk(self.image, PARTS + [('system', 8)])
        self.refused('backup_layout', rr.check_backup, self.image, digest)
        good = disk(self.image)
        data = self.image.read_bytes()
        self.refused('backup_digest', rr.check_backup, self.image, 'f' * 64)
        self.refused('backup_digest', rr.check_backup, self.image, 'short')
        for change in (data[:-512], data[:-1], data[:512] + bytes(512) + data[1024:],
                       data[:-512] + bytes(512), data[:1030] + b'!' + data[1031:],
                       data[:-33 * 512 + 6] + b'!' + data[-33 * 512 + 7:]):
            self.image.write_bytes(change)
            self.refused('backup_layout', rr.check_backup, self.image,
                         hashlib.sha256(change).hexdigest())
        # Both copies carry the same damaged entry; only the CRC can tell.
        both = bytearray(data)
        both[1030] ^= 1
        both[-33 * 512 + 6] ^= 1
        self.image.write_bytes(both)
        self.refused('backup_layout', rr.check_backup, self.image,
                     hashlib.sha256(both).hexdigest())
        # The spare copy is valid by itself but describes other partitions.
        other = self.root / 'other.img'
        disk(other, [*PARTS[:-1], ('userdata', 32)])
        mixed = data[:-33 * 512] + other.read_bytes()[-33 * 512:]
        self.image.write_bytes(mixed)
        self.refused('backup_layout', rr.check_backup, self.image,
                     hashlib.sha256(mixed).hexdigest())
        self.image.write_bytes(data)
        rr.check_backup(self.image, good)
        link = self.root / 'link'
        link.symlink_to(self.image)
        self.refused('file', rr.check_backup, link, good)

    def test_change_during_reading(self):
        digest = disk(self.image)
        original = rr.partitions

        def racing(stream, size):
            os.utime(self.image, ns=(1, 1))
            return original(stream, size)
        with mock.patch.object(rr, 'partitions', racing):
            self.refused('changed', rr.check_backup, self.image, digest)


class ContentTests(unittest.TestCase):
    def test_generated_page_and_guides(self):
        for path, content in maker.PAGES.items():
            self.assertEqual(path.read_text(encoding='utf-8'), content())
        guides = [(maker.ROOT / 'docs/release' / name).read_text(encoding='utf-8')
                  for name in ('install-and-recover.md', 'install-and-recover.en.md')]
        # Both languages show the same commands, and every command parses.
        commands = [[line.split(' ')[2:] for line in text.splitlines()
                     if line.startswith('python3 rustsimhub_release.py')] for text in guides]
        self.assertEqual(commands[0], commands[1])
        self.assertEqual({c[0] for c in commands[0]},
                         {'verify', 'verify-app', 'boards', 'backup', 'install', 'upgrade', 'recover'})
        for command in commands[0]:
            rr.parser().parse_args(command)

    def test_board_claims_match_the_repository(self):
        lock = json.loads((maker.ROOT / 'tools/rootfs/firmware/upstream.lock.json').read_text())
        led = (maker.ROOT / 'crates/status-led/src/linux.rs').read_text(encoding='utf-8')
        for board in maker.boards():
            family = board['pcb'][0].split('_')[0]
            self.assertIn(f'name: "{board["device_tree"]}"', led)
            for row in board['storage'] + board['functions'] + board['recovery']:
                for path in row['evidence']:
                    self.assertTrue((maker.ROOT / path).is_file(), path)
            for row in board['storage'] + board['functions'][:1]:
                for path in row['evidence']:
                    text = (maker.ROOT / path).read_text(encoding='utf-8')
                    self.assertIn(family, text)
        self.assertIn(lock['board'], maker.boards()[0]['pcb'])

    def test_tool_runs_alone(self):
        """Users get one file: no repository modules, no write, network or process call."""
        with tempfile.TemporaryDirectory() as folder:
            copy_ = shutil.copy(rr.__file__, folder)
            done = subprocess.run([sys.executable, '-I', copy_, '--help'], capture_output=True,
                                  timeout=30, check=False)
            self.assertEqual(done.returncode, 0, done.stderr)
        source = Path(rr.__file__).read_text(encoding='utf-8')
        for word in ('subprocess', 'socket', 'urllib', 'os.system', "'wb'", "'w'", 'write_'):
            self.assertNotIn(word, source)


@unittest.skipUnless(os.environ.get('RSH_TEST_UPDATER'), 'set the real updater path')
class UpdaterTests(Base):
    """The device updater and this tool must agree on the same package."""

    def updater(self, *arguments):
        return subprocess.run([os.environ['RSH_TEST_UPDATER'], *map(str, arguments)],
                              capture_output=True, timeout=60, check=False)

    def test_same_verdicts(self):
        payloads, package = self.root / 'payloads', self.root / 'package'
        payloads.mkdir()
        package.mkdir()
        elf = bytearray(64)
        elf[:7], elf[16], elf[18], elf[52] = b'\x7fELF\x02\x01\x01', 2, 183, 64
        for name in rr.FORMAT_FILES[2]:
            (payloads / name).write_bytes(elf if not name.endswith('.txt') else b'license')
        public, bundle = self.root / 'public', self.root / 'good.rshapp'
        public.write_bytes(self.key)
        for arguments in (('make-forwarding', self.root / 'release.seed', 'b' * 64, 207, payloads,
                           package), ('pack-application', public, package, bundle)):
            done = self.updater(*arguments)
            self.assertEqual(done.returncode, 0, done.stderr)
        good = bundle.read_bytes()
        length = struct.unpack('>I', good[8:12])[0]
        cases = {'good': good, 'tail': good + b'x', 'cut': good[:-1], 'magic': b'X' + good[1:]}
        for name, at in (('manifest', 20), ('signature', 12 + length), ('payload', len(good) - 1)):
            cases[name] = good[:at] + bytes([good[at] ^ 1]) + good[at + 1:]
        for name, data in cases.items():
            bundle.write_bytes(data)
            accepted = self.updater('verify-app-file', public, bundle).returncode == 0
            with self.subTest(name):
                self.assertEqual(accepted, name == 'good')
                if accepted:
                    self.assertEqual(rr.check_application(bundle, self.key, ['ufi003-v02']), 207)
                else:
                    with self.assertRaises(rr.Refused):
                        rr.check_application(bundle, self.key, ['ufi003-v02'])


if __name__ == '__main__':
    unittest.main()
