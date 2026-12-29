# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise the fixed-slot helper with synthetic services, never the host policy."""
import sys
import os
from pathlib import Path
import shlex
import subprocess
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
RULE = 'etc/polkit-1/rules.d/45-rustsimhub.rules'
CURRENT = (HERE.parents[1]/'firmware/system/overlay'/RULE).read_bytes()
LEGACY = b''.join(line for line in CURRENT.splitlines(True) if b'wifi.scan' not in line)

SERVICES = r'''
systemctl() {
    [[ $1 == show && $2 == -p && $4 == --value && $# == 5 ]] || return 2
    case "$5" in
        rustsimhub-core.service) echo 101 ;;
        rustsimhub-edge.service) echo 102 ;;
        rustsimhub-media.service) echo 103 ;;
        rustsimhub-forwarder.service)
            if [[ $3 == ActiveState ]]; then echo inactive; else echo 0; fi ;;
        *) return 2 ;;
    esac
}
id() {
    case "$2" in
        rustsimhub-core) echo 971 ;;
        rustsimhub-edge) echo 972 ;;
        rustsimhub-media) echo 973 ;;
        *) return 2 ;;
    esac
}
# Mock only the bounded pkcheck invocation.
timeout() {
    [[ "$1 $2 $3 $5 $6" == "3 pkcheck --process --action-id org.freedesktop.NetworkManager.wifi.scan" && $# == 6 ]] || return 2
    if [[ ${FAULT:-} == pkcheck ]]; then return 2; fi
    if [[ ${FAULT:-} == reuse ]]; then sed -i 's/5000/6000/' "${root}proc/101/stat"; fi
    case "$4" in
        101,5000,971) [[ ${FAULT:-} != ignore ]] && grep -q 'wifi.scan' "$rule" ;;
        102,5000,972) [[ ${FAULT:-} == leak ]] && grep -q 'wifi.scan' "$rule" ;;
        103,5000,973) return 1 ;;
        *) return 2 ;;
    esac
}
sleep() { :; }
'''


@unittest.skipUnless(sys.platform.startswith('linux') and os.geteuid() == 0, 'run as root or unshare -Ur')
class ScanPolicyTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.path = root / RULE
        self.path.parent.mkdir(parents=True)
        self.path.write_bytes(LEGACY)
        self.path.chmod(0o644)
        self.backup = self.path.with_name('.rustsimhub-before-wifi-scan')
        self.proc = root/'proc'
        for i in range(1, 4):
            d = self.proc/str(100+i)
            d.mkdir(parents=True)
            (d/'status').write_text(f'Uid:\t{970+i}\t{970+i}\t{970+i}\t{970+i}\n')
            (d/'stat').write_text(f'{100+i} (mock) name) S '+'0 '*18+'5000 1\n')
        # There is deliberately no target path, environment override or test mode in production.
        src = (HERE/'wifi-scan-policy.sh').read_text()
        self.assertEqual(src.count('\nroot=/\n'), 1)
        self.script = src.replace('\nroot=/\n', '\nroot='+shlex.quote(str(root)+'/')+'\n'+SERVICES)

    def invoke(self, *args, code=0, fault=''):
        res = subprocess.run(['/bin/bash', '-s', '--', *args], input=self.script, text=True,
                             env={'FAULT': fault}, capture_output=True, timeout=12)
        self.assertEqual(res.returncode, code, res.stderr + res.stdout)
        self.assertFalse(list(self.path.parent.glob('.wifi-scan.*')))
        return res.stdout

    def test_check_apply_repeat_and_rollback(self):
        ino = self.path.stat().st_ino
        self.invoke(code=3)
        self.assertEqual(self.path.stat().st_ino, ino)
        self.assertFalse(self.backup.exists())
        out = self.invoke('--apply')
        self.assertIn('core=0', out)
        self.assertIn('forwarder=inactive', out)
        self.assertEqual(self.path.read_bytes(), CURRENT)
        self.assertEqual(self.backup.read_bytes(), LEGACY)
        self.assertEqual(self.backup.stat().st_mode & 0o777, 0o600)
        ino = self.path.stat().st_ino
        self.invoke('--apply')
        self.invoke('--check')
        self.assertEqual(self.path.stat().st_ino, ino)
        self.invoke('--rollback')
        self.invoke('--rollback')
        self.assertEqual(self.path.read_bytes(), LEGACY)
        self.invoke('--apply')
        self.assertEqual(self.path.read_bytes(), CURRENT)

    def test_refuses_unknown_bytes_unsafe_file_and_directory(self):
        self.invoke('--apply', 'other', code=1)
        self.path.write_bytes(LEGACY+b'// changed\n')
        self.invoke('--apply', code=1)
        self.path.write_bytes(LEGACY)
        self.path.chmod(0o664)
        self.invoke('--apply', code=1)
        self.path.chmod(0o644)
        self.path.parent.chmod(0o777)
        self.invoke('--apply', code=1)
        self.assertFalse(self.backup.exists())
        self.assertEqual(self.path.read_bytes(), LEGACY)

    def test_refuses_hardlinks_symlinks_and_unknown_backup(self):
        other = self.path.with_name('other')
        self.backup.write_bytes(b'not a backup')
        self.backup.chmod(0o600)
        self.invoke('--apply', code=1)
        self.backup.unlink()
        self.backup.symlink_to(other)
        self.invoke('--apply', code=1)
        self.assertFalse(other.exists())
        self.backup.unlink()
        os.link(self.path, other)
        self.invoke('--apply', code=1)
        self.path.unlink()
        self.path.symlink_to(other)
        self.invoke('--apply', code=1)
        self.assertEqual(other.read_bytes(), LEGACY)

    def test_no_rollback_without_intact_local_preimage(self):
        self.path.write_bytes(CURRENT)
        self.invoke('--rollback', code=1)
        self.assertEqual(self.path.read_bytes(), CURRENT)

    def test_damaged_backup_never_replaces_live_policy_or_gets_consumed(self):
        self.invoke('--apply')
        self.backup.write_bytes(b'broken')
        for data in (CURRENT, LEGACY):
            self.path.write_bytes(data)
            ino = self.path.stat().st_ino
            self.invoke('--rollback', code=1)
            self.assertEqual(self.path.stat().st_ino, ino)
            self.assertEqual(self.path.read_bytes(), data)
            self.assertEqual(self.backup.read_bytes(), b'broken')

    def test_preflight_and_lock_fail_closed(self):
        import fcntl
        lock = os.open(self.path.parent, os.O_RDONLY | os.O_DIRECTORY)
        try:
            fcntl.flock(lock, fcntl.LOCK_EX)
            self.invoke('--apply', code=1)
        finally:
            os.close(lock)
        self.invoke('--apply', code=1, fault='pkcheck')
        self.invoke('--apply', code=1, fault='reuse')
        self.assertFalse(self.backup.exists())
        self.assertEqual(self.path.read_bytes(), LEGACY)

    def test_failed_reload_and_privilege_spill_restore_old_bytes(self):
        for failure in ('ignore', 'leak'):
            with self.subTest(failure=failure):
                out = self.invoke('--apply', code=1, fault=failure)
                self.assertIn('restored legacy policy', out)
                self.assertEqual(self.path.read_bytes(), LEGACY)


if __name__ == '__main__':
    unittest.main()
