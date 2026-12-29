# SPDX-License-Identifier: AGPL-3.0-only
"""Run only with isolated Linux root. All state and uid assignments are synthetic."""
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
PREPARE = ROOT / 'firmware/system/overlay/usr/local/libexec/rustsimhub-core-prepare'
UNIT = ROOT / 'tools/nkn-usage-checkin/rustsimhub-usage-checkin.service'
CONTROL = '/run/rustsimhub-usage-control'


@unittest.skipUnless(hasattr(os, 'geteuid') and os.geteuid() == 0 and shutil.which('bwrap'),
                     'requires Linux root and isolated mount namespaces')
class UsageControl(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.prepare_file = Path(tmp.name) / 'prepare'
        self.prepare_file.write_bytes(PREPARE.read_bytes())
        self.prepare_file.chmod(0o555)
        self.core = Path(tmp.name) / 'core'
        self.state = self.core / 'state'
        self.control = self.state / 'usage-checkin-control'
        for path in (self.core, self.state, self.core/'archive'):
            path.mkdir(mode=0o700)
            os.chown(path, 986, 986)
        self.box = ['bwrap', '--unshare-ipc', '--unshare-uts', '--unshare-net', '--unshare-pid', '--die-with-parent', '--cap-add', 'CAP_SETUID', '--cap-add', 'CAP_SETGID', '--ro-bind', '/usr', '/usr',
                    '--symlink', 'usr/bin', '/bin', '--symlink', 'usr/lib', '/lib',
                    '--symlink', 'usr/lib64', '/lib64', '--dev', '/dev', '--proc', '/proc',
                    '--tmpfs', '/var', '--dir', '/var/lib', '--dir', '/run', '--chdir', '/']

    def prepare(self):
        # Only the unrelated migration program is a placeholder.
        subprocess.run([*self.box, '--tmpfs', '/usr/libexec', '--dir', '/usr/libexec/rustsimhub',
                        '--ro-bind', '/usr/bin/true', '/usr/libexec/rustsimhub/rustsimhub-migrate',
                        '--ro-bind', self.prepare_file, '/prepare', '--bind', self.core, '/var/lib/rustsimhub-core',
                        'setpriv', '--reuid=986', '--regid=986', '--clear-groups', '/bin/sh', '-ec', 'umask 077; sh /prepare'], check=True)

    def test_stop_visible_without_exposing_state(self):
        self.prepare()
        self.assertEqual(stat.S_IMODE(self.control.stat().st_mode), 0o711)
        self.assertEqual(self.control.stat().st_uid, 986)
        self.assertEqual(stat.S_IMODE(self.state.stat().st_mode), 0o700)
        marker = self.control / 'disabled'
        marker.touch(mode=0o600)
        os.chown(marker, 986, 986)
        self.prepare()
        self.assertTrue(marker.exists())
        mapping = next(s.split('=',1)[1] for s in UNIT.read_text().splitlines()
                       if s.startswith('BindReadOnlyPaths='))
        source, destination = mapping.split(':')
        self.assertEqual(source, '/var/lib/rustsimhub/rustsimhub-v1/core/state/usage-checkin-control')
        self.assertEqual(destination, CONTROL)
        subprocess.run([*self.box, '--ro-bind', self.control, destination, 'setpriv',
                        '--reuid=61234', '--regid=61234', '--clear-groups', '/bin/sh', '-ec',
                        'cd /run/rustsimhub-usage-control; test -f disabled; test ! -r disabled; '
                        'test ! -w .; test ! -r .; test ! -e /var/lib/rustsimhub-core/state; '
                        'test ! -e /var/lib/rustsimhub'], check=True)

    def test_existing_ledger_cannot_implicitly_enable_legacy_timer(self):
        (self.state/'usage-participation').mkdir(mode=0o700)
        self.prepare()
        self.assertFalse(self.control.exists())


if __name__ == '__main__':
    unittest.main()
