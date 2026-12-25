#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
import contextlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

import setup


def run(*args):
    subprocess.run(['openssl', *map(str, args)], check=True, capture_output=True)


def authority(base, name='ca'):
    run('req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:P-256', '-nodes', '-days', '2',
        '-subj', '/CN=synthetic ' + name, '-keyout', base / f'{name}.key', '-out', base / f'{name}.pem')


def issue(base, hostname, name='leaf', ca='ca'):
    run('req', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:P-256', '-nodes', '-subj', '/CN=relay',
        '-keyout', base / f'{name}.key', '-out', base / f'{name}.csr')
    extension = base / f'{name}.ext'
    extension.write_text(f'subjectAltName=DNS:{hostname}\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n')
    run('x509', '-req', '-in', base / f'{name}.csr', '-CA', base / f'{ca}.pem', '-CAkey', base / f'{ca}.key',
        '-CAcreateserial', '-days', '2', '-extfile', extension, '-out', base / f'{name}.pem')


class Setup(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.directory = tempfile.TemporaryDirectory()
        cls.base = Path(cls.directory.name)
        authority(cls.base)
        authority(cls.base, 'other')
        issue(cls.base, 'relay.example.org')

    @classmethod
    def tearDownClass(cls):
        cls.directory.cleanup()

    def call(self, out, **changes):
        options = {'hostname': 'relay.example.org', 'address': '9.9.9.9', 'certificate': self.base / 'leaf.pem',
                   'key': self.base / 'leaf.key', 'ca': self.base / 'ca.pem', 'out': self.base / out, **changes}
        said = io.StringIO()
        with contextlib.redirect_stdout(said):
            setup.main([part for k, v in options.items() for part in ('--' + k.replace('_', '-'), str(v))])
        return said.getvalue(), self.base / out

    def test_both_sides_share_one_new_secret_that_is_not_printed(self):
        said, out = self.call('good')
        registration = json.loads((out / 'remote.json').read_text())
        configuration = (out / 'turnserver.conf').read_text().splitlines()
        self.assertEqual(sorted(registration), ['address', 'ca_der', 'hostname', 'protocol', 'relay_handle', 'secret'])
        self.assertEqual((registration['protocol'], registration['address']), (3, '9.9.9.9:5349'))
        self.assertIn('static-auth-secret=' + registration['secret'], configuration)
        self.assertGreaterEqual(len(registration['secret']), 32)
        self.assertNotIn(registration['secret'], said)
        self.assertEqual(out.stat().st_mode & 0o777, 0o700)
        for name in ('remote.json', 'turnserver.conf'):
            self.assertEqual((out / name).stat().st_mode & 0o777, 0o600)
        second = json.loads((self.call('again')[1] / 'remote.json').read_text())
        self.assertNotEqual(second['secret'], registration['secret'])

    def test_the_relay_is_encrypted_only_and_forwards_only_to_itself(self):
        lines = (self.call('strict')[1] / 'turnserver.conf').read_text().splitlines()
        for line in ('no-udp', 'no-tcp', 'no-dtls', 'no-tcp-relay', 'no-cli', 'use-auth-secret',
                     'denied-peer-ip=0.0.0.0-255.255.255.255'):
            self.assertIn(line, lines)
        self.assertEqual([x for x in lines if x.startswith('allowed-peer-ip')], ['allowed-peer-ip=9.9.9.9'])
        cloud = (self.call('cloud', private_address='172.31.0.2')[1] / 'turnserver.conf').read_text().splitlines()
        self.assertIn('external-ip=9.9.9.9/172.31.0.2', cloud)
        self.assertIn('listening-ip=172.31.0.2', cloud)

    def test_an_earlier_secret_is_never_overwritten(self):
        _, out = self.call('kept')
        before = (out / 'remote.json').read_bytes()
        with self.assertRaises(SystemExit):
            self.call('kept')
        self.assertEqual((out / 'remote.json').read_bytes(), before)

    def test_what_the_device_would_refuse_is_refused_here(self):
        issue(self.base, 'other.example.org', 'wrong')
        for number, changes in enumerate([
                {'hostname': 'other.example.org'}, {'hostname': '9.9.9.9'}, {'hostname': 'relay.example.org\nno-auth'},
                {'address': '10.0.0.1'}, {'address': '100.64.0.1'}, {'address': 'relay'}, {'port': 80}, {'port': 50000},
                {'private_address': 'x\nno-auth'}, {'ca': self.base / 'other.pem'}, {'key': self.base / 'ca.key'},
                {'certificate': self.base / 'wrong.pem'}, {'certificate': self.base / 'missing.pem'}]):
            with self.subTest(changes=changes), self.assertRaises(SystemExit) as refused:
                self.call(f'bad{number}', **changes)
            self.assertNotIn(refused.exception.code, (0, None))
            self.assertFalse((self.base / f'bad{number}').exists())


if __name__ == '__main__':
    unittest.main()
