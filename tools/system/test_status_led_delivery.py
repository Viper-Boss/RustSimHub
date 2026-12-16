# SPDX-License-Identifier: AGPL-3.0-only
"""Verify status-led unit contract and rollback-safe supplemental installation."""
import hashlib
import pathlib
import stat
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
INSTALLER = ROOT / 'tools/system/install-status-led.sh'
UNIT = ROOT / 'firmware/system/overlay/etc/systemd/system/rustsimhub-status-led.service'


class StatusLedUnitContractTests(unittest.TestCase):
    def test_unit_supports_ufi003_and_ufi001c_without_opening_sysfs(self):
        text = UNIT.read_text()
        self.assertIn('ConditionPathExists=|/sys/class/leds/green:wan/brightness', text)
        self.assertIn('ConditionPathExists=|/sys/class/leds/green:wlan/brightness', text)
        self.assertIn('RuntimeDirectory=rustsimhub-status-led', text)
        self.assertIn('CapabilityBoundingSet=', text)
        for channel in (
            '-/sys/devices/platform/leds/leds/red:',
            '-/sys/devices/platform/leds/leds/green:wan',
            '-/sys/devices/platform/leds/leds/blue:',
            '-/sys/devices/platform/leds/leds/red:power',
            '-/sys/devices/platform/leds/leds/green:wlan',
            '-/sys/devices/platform/leds/leds/blue:wan',
        ):
            self.assertIn(channel, text)
        # Never open all of /sys or the entire leds parent directory.
        for line in text.splitlines():
            if line.startswith('ReadWritePaths='):
                for entry in line.split('=', 1)[1].split():
                    self.assertNotIn(entry.lstrip('-'), ('/sys', '/sys/class/leds', '/sys/devices/platform/leds/leds'))


class StatusLedInstallerTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.tmp.name) / 'sysroot'
        (self.root / 'sys/firmware/devicetree/base').mkdir(parents=True)
        (self.root / 'etc/systemd/system').mkdir(parents=True)
        (self.root / 'etc/rustsimhub').mkdir(parents=True)
        self.binary = pathlib.Path(self.tmp.name) / 'rustsimhub-status-led'
        self.binary.write_bytes(b'synthetic-status-led-binary')
        self.sha = hashlib.sha256(self.binary.read_bytes()).hexdigest()

    def tearDown(self):
        self.tmp.cleanup()

    def set_board(self, compatible: bytes):
        (self.root / 'sys/firmware/devicetree/base/compatible').write_bytes(compatible)

    def run_installer(self, *args):
        return subprocess.run(
            ['sh', str(INSTALLER), *args, '--root', str(self.root), '--no-systemctl'],
            capture_output=True,
            text=True,
        )

    def test_install_and_rollback_on_ufi001c_and_ufi003(self):
        for idx, compat in enumerate((b'thwc,ufi003\0qcom,msm8916\0', b'thwc,ufi001c\0qcom,msm8916\0')):
            self.set_board(compat)
            backup = pathlib.Path(self.tmp.name) / f'backup-{idx}'
            res = self.run_installer(
                '--binary', str(self.binary),
                '--sha256', self.sha,
                '--unit', str(UNIT),
                '--backup-dir', str(backup),
                '--skip-elf-check',
            )
            self.assertEqual(res.returncode, 0, res.stderr)
            bin_dst = self.root / 'usr/libexec/rustsimhub/rustsimhub-status-led'
            wants_dst = self.root / 'etc/systemd/system/multi-user.target.wants/rustsimhub-status-led.service'
            conf_dst = self.root / 'etc/rustsimhub/status-led.conf'
            self.assertEqual(bin_dst.read_bytes(), self.binary.read_bytes())
            self.assertEqual(stat.S_IMODE(bin_dst.stat().st_mode), 0o555)
            self.assertTrue(wants_dst.is_symlink())
            self.assertEqual(conf_dst.read_text(), 'auto\n')

            rb = self.run_installer('--rollback', str(backup))
            self.assertEqual(rb.returncode, 0, rb.stderr)
            self.assertFalse(bin_dst.exists())
            self.assertFalse(wants_dst.exists())
            self.assertFalse(conf_dst.exists())

    def test_preserves_explicit_off_config(self):
        self.set_board(b'thwc,ufi001c\0qcom,msm8916\0')
        conf_dst = self.root / 'etc/rustsimhub/status-led.conf'
        conf_dst.write_text('off')  # no trailing newline must still be preserved as off
        conf_dst.chmod(0o644)
        backup = pathlib.Path(self.tmp.name) / 'backup-off'
        res = self.run_installer(
            '--binary', str(self.binary),
            '--sha256', self.sha,
            '--unit', str(UNIT),
            '--backup-dir', str(backup),
            '--skip-elf-check',
        )
        self.assertEqual(res.returncode, 0, res.stderr)
        self.assertEqual(conf_dst.read_text(), 'off')
        self.assertIn('mode=off', res.stdout)

    def test_rejects_invalid_mode_missing_unit_ambiguous_board_and_incomplete_rollback(self):
        # 1. Invalid mode must fail BEFORE replacing binary.
        self.set_board(b'thwc,ufi001c\0qcom,msm8916\0')
        conf_dst = self.root / 'etc/rustsimhub/status-led.conf'
        conf_dst.write_text('bogus\n')
        bin_dst = self.root / 'usr/libexec/rustsimhub/rustsimhub-status-led'
        bin_dst.parent.mkdir(parents=True, exist_ok=True)
        bin_dst.write_bytes(b'original-binary')
        res = self.run_installer(
            '--binary', str(self.binary), '--sha256', self.sha,
            '--unit', str(UNIT), '--backup-dir', str(pathlib.Path(self.tmp.name) / 'b-bad-mode'),
            '--skip-elf-check',
        )
        self.assertNotEqual(res.returncode, 0)
        self.assertEqual(bin_dst.read_bytes(), b'original-binary')
        conf_dst.unlink()

        # 2. Missing unit (neither --unit nor installed unit) must fail.
        res = self.run_installer(
            '--binary', str(self.binary), '--sha256', self.sha,
            '--backup-dir', str(pathlib.Path(self.tmp.name) / 'b-no-unit'),
            '--skip-elf-check',
        )
        self.assertNotEqual(res.returncode, 0)

        # 3. Ambiguous board matching both ufi003 and ufi001c must fail.
        self.set_board(b'thwc,ufi003\0thwc,ufi001c\0')
        res = self.run_installer(
            '--binary', str(self.binary), '--sha256', self.sha,
            '--unit', str(UNIT), '--backup-dir', str(pathlib.Path(self.tmp.name) / 'b-both-boards'),
            '--skip-elf-check',
        )
        self.assertNotEqual(res.returncode, 0)

        # 4. Rollback refuses when manifest says binary=present but backup binary is missing.
        self.set_board(b'thwc,ufi003\0qcom,msm8916\0')
        backup = pathlib.Path(self.tmp.name) / 'b-incomplete'
        ok = self.run_installer(
            '--binary', str(self.binary), '--sha256', self.sha,
            '--unit', str(UNIT), '--backup-dir', str(backup),
            '--skip-elf-check',
        )
        self.assertEqual(ok.returncode, 0, ok.stderr)
        (backup / 'rustsimhub-status-led').unlink()
        rb = self.run_installer('--rollback', str(backup))
        self.assertNotEqual(rb.returncode, 0)

        # 5. Truncating backup binary to 0 bytes must refuse rollback and keep installed binary intact.
        backup_trunc = pathlib.Path(self.tmp.name) / 'b-trunc'
        ok = self.run_installer(
            '--binary', str(self.binary), '--sha256', self.sha,
            '--unit', str(UNIT), '--backup-dir', str(backup_trunc),
            '--skip-elf-check',
        )
        self.assertEqual(ok.returncode, 0, ok.stderr)
        (backup_trunc / 'rustsimhub-status-led').chmod(0o644)
        (backup_trunc / 'rustsimhub-status-led').write_bytes(b'')
        rb_trunc = self.run_installer('--rollback', str(backup_trunc))
        self.assertNotEqual(rb_trunc.returncode, 0)
        self.assertEqual(bin_dst.read_bytes(), self.binary.read_bytes())

        # An absent flag must never delete a live file when the backup contradicts it.
        manifest = backup_trunc / 'manifest'
        original = manifest.read_text()
        manifest.write_text(original.replace('binary=present', 'binary=absent'))
        conflict = self.run_installer('--rollback', str(backup_trunc))
        self.assertNotEqual(conflict.returncode, 0)
        self.assertEqual(bin_dst.read_bytes(), self.binary.read_bytes())
        manifest.write_text(original)

        # 6. Deleting wants= line from manifest must refuse rollback without changing target.
        manifest_path = backup_trunc / 'manifest'
        (backup_trunc / 'rustsimhub-status-led').write_bytes(self.binary.read_bytes())
        lines = [l for l in manifest_path.read_text().splitlines() if not l.startswith('wants=')]
        manifest_path.write_text('\n'.join(lines) + '\n')
        rb_wants = self.run_installer('--rollback', str(backup_trunc))
        self.assertNotEqual(rb_wants.returncode, 0)
        self.assertEqual(bin_dst.read_bytes(), self.binary.read_bytes())

    def test_rejects_bad_digest_and_unknown_board(self):
        self.set_board(b'thwc,ufi003\0qcom,msm8916\0')
        bad_sha = self.run_installer(
            '--binary', str(self.binary),
            '--sha256', '0' * 64,
            '--backup-dir', str(pathlib.Path(self.tmp.name) / 'b1'),
            '--skip-elf-check',
        )
        self.assertNotEqual(bad_sha.returncode, 0)
        self.assertFalse((self.root / 'usr/libexec/rustsimhub/rustsimhub-status-led').exists())

        self.set_board(b'vendor,unknown\0qcom,msm8916\0')
        bad_board = self.run_installer(
            '--binary', str(self.binary),
            '--sha256', self.sha,
            '--backup-dir', str(pathlib.Path(self.tmp.name) / 'b2'),
            '--skip-elf-check',
        )
        self.assertNotEqual(bad_board.returncode, 0)
        self.assertFalse((self.root / 'usr/libexec/rustsimhub/rustsimhub-status-led').exists())


if __name__ == '__main__':
    unittest.main()
