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


@unittest.skipUnless(hasattr(os, 'geteuid') and os.geteuid() == 0 and shutil.which('unshare'),
                     'requires Linux root and isolated mount namespaces')
class UsageControl(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.core = Path(tmp.name) / 'core'
        self.state = self.core / 'state'
        self.control = self.state / 'usage-checkin-control'
        for path in (self.core, self.state, self.core/'archive'):
            path.mkdir(mode=0o700)
            os.chown(path, 986, 986)
        self.root = Path(tmp.name) / 'root'
        self.root.mkdir(mode=0o755)
        self.root.chmod(0o755)
        for sub in ('usr/bin', 'usr/lib', 'usr/libexec/rustsimhub', 'var/lib/rustsimhub-core',
                    'run/rustsimhub-usage-control'):
            (self.root/sub).mkdir(parents=True, exist_ok=True)
        # A preceding fixture may leave umask 077. Only the synthetic system
        # directories need traversal by both users. Core state stays 0700.
        for directory in self.root.rglob('*'):
            directory.chmod(0o755)
        for name in ('bin', 'lib'):
            (self.root/name).symlink_to('usr/'+name)
        (self.root/'prepare').write_bytes(PREPARE.read_bytes())
        (self.root/'prepare').chmod(0o444)
        (self.root/'usr/libexec/rustsimhub/rustsimhub-migrate').symlink_to('/usr/bin/true')

    def isolated(self, uid, source, target, script):
        # A single-ID user namespace cannot exercise two distinct host UIDs.
        # Keep the host UID map and confine mounts to this disposable namespace.
        subprocess.run(['unshare', '--mount', '--propagation', 'private', '--net',
                        '--ipc', '--uts', '--pid', '--fork', '/bin/sh', '-ec', """
            root=$1
            for dir in /usr/bin /usr/lib /usr/lib64; do
                if test -d "$dir"; then
                    mkdir -p "$root$dir"
                    mount -o bind,ro "$dir" "$root$dir"
                fi
            done
            if test -d /lib64; then
                mkdir -p "$root/lib64"
                mount -o bind,ro /lib64 "$root/lib64"
            fi
            mount -o "$2" "$3" "$root$4"
            exec chroot --userspec="$5:$5" --groups="$5" "$root" /bin/sh -ec "$6"
        """, 'fixture', self.root, 'bind' if uid == 986 else 'bind,ro',
                        source, target, str(uid), script], check=True)

    def prepare(self):
        self.isolated(986, self.core, '/var/lib/rustsimhub-core', 'umask 077; sh /prepare')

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
        self.isolated(61234, self.control, destination,
                      'test "$(id -u)" = 61234; '
                      'cd /run/rustsimhub-usage-control; test -f disabled; test ! -r disabled; '
                      'test ! -w .; test ! -r .; test ! -e /var/lib/rustsimhub-core/state; '
                      'test ! -e /var/lib/rustsimhub')

    def test_existing_ledger_cannot_implicitly_enable_legacy_timer(self):
        (self.state/'usage-participation').mkdir(mode=0o700)
        self.prepare()
        self.assertFalse(self.control.exists())


if __name__ == '__main__':
    unittest.main()
