# SPDX-License-Identifier: AGPL-3.0-only
"""Offline tests. No real system unit, hardware or network access."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

from web_boot_order import HEADLESS, verify_headless, MOUNT, ORDER, PROFILE, STORAGE, verify_order

OVERLAY = PROFILE.parent / "overlay/etc/systemd/system"


class OrderTests(unittest.TestCase):
    def test_boot_transaction(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for unit in (STORAGE, "rustsimhub-firstboot.service", "var-lib-rustsimhub.mount"):
                body = (OVERLAY / unit).read_text()
                (root / unit).write_text("\n".join(
                    "ExecStart=/bin/true" if line.startswith("ExecStart=") else line
                    for line in body.splitlines()) + "\n")
            shutil.copyfile(PROFILE / "web-spool.mount.in", root / MOUNT)
            for relative, template in ORDER.items():
                (root / relative).parent.mkdir()
                shutil.copyfile(PROFILE / template, root / relative)
            # systemd must see the escaped unit, and the storage service must
            # not acquire a default After=sysinit.target edge (a boot cycle).
            self.assertEqual(subprocess.check_output(
                ["systemd-escape", "--path", "--suffix=mount", "/opt/rustsimhub/web-update"],
                text=True).strip(), MOUNT)
            result = subprocess.run(
                ["systemd-analyze", "verify", "--man=no", "--generators=no",
                 str(root / STORAGE), str(root / MOUNT), str(root / "rustsimhub-firstboot.service")],
                env=dict(os.environ, SYSTEMD_UNIT_PATH=tmp+":", SYSTEMD_LOG_LEVEL="debug"),
                capture_output=True, text=True, timeout=20)
            logs = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, logs[-1500:])
            self.assertIn("Before: local-fs.target", logs)
            self.assertIn("After: "+STORAGE, logs)
            self.assertIn("Requires: "+STORAGE, logs)
            self.assertNotIn("ordering cycle", logs.lower())


@unittest.skipUnless(os.geteuid() == 0, "needs root for synthetic file owners")
class InstallerTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = root = Path(temp.name)
        self.units = root / "etc/systemd/system"
        self.units.mkdir(parents=True)
        shutil.copyfile(OVERLAY / STORAGE, self.units / STORAGE).chmod(0o644)
        self.app = root / "app"
        self.opt = root / "opt/rustsimhub"
        self.opt.mkdir(parents=True)
        self.app.mkdir(mode=0o700)
        (self.app / "versions").mkdir()
        (self.opt / "versions").mkdir()
        (root / "ab-system.json").touch()
        for template in (*ORDER.values(), "web-spool.mount.in"):
            shutil.copyfile(PROFILE / template, root / template)
        # Substitute paths and system manager only inside this private test copy.
        source = (PROFILE/"install-boot-order.sh").read_text()
        for old, new in (("/etc/systemd/system", "etc/systemd/system"),
                         ("/var/lib/rustsimhub/rustsimhub-v1/system/app", "app"),
                         ("/opt/rustsimhub", "opt/rustsimhub"),
                         ("/usr/share/rustsimhub/ab-system.json", "ab-system.json"),
                         ("/dev/disk/by-partlabel/RSH_APPS", "app")):
            source = source.replace(old, str(root / new))
        self.script = root / "install.sh"
        mocks = r'''
# Model the existing checked versions bind with the same inode.
stat() {
    if test -f mounted && test "$3" = "$PWD/opt/rustsimhub/web-update"; then
        command stat "$1" "$2" "$PWD/app/web-upload-spool"
    elif test "$3" = "$PWD/opt/rustsimhub/versions"; then
        command stat "$1" "$2" "$PWD/app/versions"
    else
        command stat "$@"
    fi
}
mountpoint() {
    test -f mounted && test "$2" = "$PWD/opt/rustsimhub/web-update"
}
findmnt() {
    case "$*" in
        *LABEL) echo RSH_APPS;;
        *FSTYPE) echo ext4;;
        *SOURCE) echo "$app";;
        *) exit 97;;
    esac
}
busctl() {
    test "$*" = "call org.freedesktop.systemd1 /org/freedesktop/systemd1 org.freedesktop.systemd1.Manager SetShowStatus s no" || exit 92
    test ! -e fail-manager || return 1
    touch quiet
}
systemctl() {
    case "$*" in
        "show -p ShowStatus --value") if test -e quiet; then echo no; else echo yes; fi;;
        *DefaultDependencies*) echo no;;
        *Before*) echo local-fs.target;;
        *Requires*|*After*) echo "$storage";;
        *web-update*ActiveState*) echo inactive;;
        daemon-reload|is-enabled*|is-active*) return 0;;
        *) exit 98;;
    esac
}
verify_units() { test ! -e fail; }
'''
        self.script.write_text(source.replace("check_inputs() {", mocks+"\ncheck_inputs() {")
                               .replace("systemd-analyze verify", "verify_units")
                               )
        self.early, self.order = [self.units / path for path in ORDER]
        self.mount = self.units / MOUNT

    def run_apply(self, success, action="--apply"):
        result = subprocess.run(["sh", "-x", str(self.script), action], cwd=self.root,
                                capture_output=True, text=True, timeout=15)
        self.assertEqual(result.returncode == 0, success, result.stderr.replace(str(self.root), '.')[-1200:])

    def test_new_and_existing_are_idempotent_and_image_gate_rejects_drift(self):
        self.run_apply(True)
        verify_order(self.root)
        verify_headless(self.root)
        manager = self.root / HEADLESS
        self.assertEqual(manager.read_bytes(), (PROFILE.parent / "overlay" / HEADLESS).read_bytes())
        manager_inode = manager.stat().st_ino
        self.assertEqual((self.app/"web-upload-spool/inbox").stat().st_uid, 986)
        inode = self.mount.stat().st_ino
        self.run_apply(True)
        self.assertEqual(self.mount.stat().st_ino, inode)
        self.assertEqual(manager.stat().st_ino, manager_inode)
        self.assertTrue((self.root/"quiet").exists())
        self.order.write_text("[Unit]\n")
        with self.assertRaises(ValueError):
            verify_order(self.root)
        self.run_apply(False)
        self.assertEqual(self.order.read_text(), "[Unit]\n")

    def test_manager_conflicts_and_activation_failure(self):
        manager = self.root / HEADLESS
        manager.parent.symlink_to(self.root)
        self.run_apply(False)
        self.assertFalse((self.root/manager.name).exists())
        manager.parent.unlink()
        manager.parent.mkdir()
        manager.write_text("[Manager]\nShowStatus=yes\n")
        self.run_apply(False)
        self.assertIn("ShowStatus=yes", manager.read_text())
        manager.unlink()
        manager.symlink_to(self.root / "missing")
        self.run_apply(False)
        self.assertTrue(manager.is_symlink())
        manager.unlink()
        (self.root/"fail-manager").touch()
        self.run_apply(False)
        self.assertFalse(manager.exists())
        self.assertFalse(self.early.exists())
        self.assertFalse(self.mount.exists())

    def test_check_requires_live_bind_and_preserves_extra_preflight(self):
        self.run_apply(True)
        self.run_apply(False, "--check")
        target = self.opt / "web-update"
        for name in ("backup", "inbox"):
            (target / name).mkdir(mode=0o700)
        os.chown(target / "inbox", 986, 986)
        (self.root / "mounted").touch()
        self.run_apply(True, "--check")
        original = self.early.read_text() + "\n[Service]\nExecStartPre=/bin/true\n"
        self.early.write_text(original)
        self.run_apply(True, "--check")
        self.run_apply(False)
        self.assertEqual(original, self.early.read_text())
        (target / "backup").rmdir()
        (target / "backup").symlink_to(self.app / "web-upload-spool/backup")
        self.run_apply(False, "--check")

    def test_existing_mount_and_failed_verification_preserve_original(self):
        shutil.copyfile(self.root / "web-spool.mount.in", self.mount).chmod(0o644)
        (self.root / "fail").touch()
        self.run_apply(False)
        self.assertTrue(self.mount.is_file())
        self.assertFalse((self.root/HEADLESS).exists())
        self.assertFalse(self.order.exists())
        self.assertFalse(self.early.exists())
        (self.root / "fail").unlink()
        self.run_apply(True)
        verify_order(self.root)

    def test_refuses_pending_data_links_and_tampered_bundle(self):
        inbox = self.opt / "web-update/inbox"
        inbox.mkdir(parents=True, mode=0o700)
        os.chown(inbox, 986, 986)
        upload = inbox / "keep"
        upload.write_text("pending")
        self.run_apply(False)
        self.assertEqual(upload.read_text(), "pending")
        upload.unlink()
        self.order.parent.symlink_to(self.root)
        self.run_apply(False)
        self.assertFalse((self.root / self.order.name).exists())
        self.order.parent.unlink()
        (self.root / "web-spool-order.conf").write_text("[Unit]\n")
        self.run_apply(False)
        self.assertFalse(self.mount.exists())

    def test_ext4_roundtrip_both_slots(self):
        self.run_apply(True)
        for slot in ("A", "B"):
            image = self.root / (slot + ".img")
            subprocess.run(["mke2fs", "-t", "ext4", "-q", "-F", "-L", "RSH_" + slot,
                            "-d", str(self.root / "etc"), str(image), "12M"],
                           check=True, capture_output=True, timeout=20)
            subprocess.run(["e2fsck", "-fn", str(image)], check=True, capture_output=True, timeout=20)
            manager = subprocess.check_output(
                ["debugfs", "-R", "cat /" + str(HEADLESS.relative_to("etc")), str(image)],
                stderr=subprocess.DEVNULL, timeout=15)
            self.assertEqual(manager, (PROFILE.parent / "overlay" / HEADLESS).read_bytes())
            for relative, template in ORDER.items():
                out = subprocess.run(["debugfs", "-R", "cat /systemd/system/" + relative, str(image)],
                                     check=True, capture_output=True, timeout=15)
                self.assertEqual(out.stdout, (PROFILE / template).read_bytes())


@unittest.skipUnless(os.geteuid() == 0, "needs root for synthetic file owners")
class PlaceholderTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.app = self.root / "app"
        self.app.mkdir(mode=0o700)
        self.spool = self.app / "web-upload-spool"
        self.spool.mkdir()
        self.spool.chmod(0o755)
        self.inbox = self.spool / "inbox"
        for path in (self.inbox, self.spool / "backup", self.app / "web-update-health"):
            path.mkdir(mode=0o700)
        os.chown(self.inbox, 986, 986)
        path = PROFILE.parent / "overlay/usr/local/libexec/rustsimhub-ab-storage"
        body = path.read_text()
        functions = body[body.index("safe_directory()"):body.index('case "$(ab_profile)"')]
        self.cmd = 'set -eu\nbase=$1\n' + functions + '\nretire_web_placeholders "$base/app"\n'

    def attempt(self, expected):
        result = subprocess.run(["sh", "-c", self.cmd, "test", str(self.root)], capture_output=True,
                                text=True, timeout=10)
        self.assertEqual(result.returncode == 0, expected, result.stderr)

    def test_exact_empty_tree_only_and_repeated_boot(self):
        self.attempt(True)
        self.assertEqual(list(self.app.iterdir()), [])
        self.attempt(True)

    def test_reject_before_any_removal(self):
        for entry in (self.spool / "backup/keep", self.app / "web-update-health/keep",
                      self.app / "unrecognized", self.spool / ".hidden"):
            entry.write_bytes(b"pending")
            self.attempt(False)
            self.assertTrue(self.inbox.exists())
            self.assertEqual(entry.read_bytes(), b"pending")
            entry.unlink()
        self.inbox.chmod(0o755)
        self.attempt(False)
        self.inbox.rmdir()
        self.inbox.symlink_to(self.root)
        self.attempt(False)
        self.assertTrue(self.inbox.is_symlink())
