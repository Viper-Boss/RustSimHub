# SPDX-License-Identifier: AGPL-3.0-only
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

OVERLAY = Path(__file__).resolve().parents[2] / "firmware/system/overlay"
SCRIPT = OVERLAY / "usr/local/libexec/rustsimhub-usb-maintenance"


class UsbMaintenanceTests(unittest.TestCase):
    def test_requires_the_kernel_tty_before_dispatch(self):
        result = subprocess.run(["bash", str(SCRIPT)], input="RSHUSB1 IDENTIFY\n",
                                text=True, capture_output=True, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, "")
        unit = (OVERLAY / "etc/systemd/system/rustsimhub-usb-maintenance.service").read_text()
        for entry in ("BindsTo=dev-ttyGS0.device", "TTYPath=/dev/ttyGS0", "StandardInput=tty", "StandardOutput=tty"):
            self.assertIn(entry, unit)
        # Do not mark an executor stuck on a disconnected serial port as ready.
        for key, value in (("Type", "exec"), ("TTYReset", "no"), ("TimeoutStartSec", "15s")):
            self.assertEqual([line for line in unit.splitlines() if line.startswith(key + "=")],
                             [key + "=" + value])

    def test_no_kernel_capabilities_or_raw_network_access(self):
        units = OVERLAY / "etc/systemd/system"
        for role in ("usb-maintenance", "bluetooth-mode"):
            with self.subTest(role=role):
                unit = (units / f"rustsimhub-{role}.service").read_text().splitlines()
                for key, value in {
                    "CapabilityBoundingSet": "", "AmbientCapabilities": "", "User": "root",
                    "NoNewPrivileges": "yes", "DevicePolicy": "closed",
                    "RestrictAddressFamilies": "AF_UNIX", "ProtectSystem": "strict",
                    "KillMode": "control-group", "RestrictNamespaces": "yes",
                    "ReadWritePaths": "/var/lib/rustsimhub/rustsimhub-v1/system",
                }.items():
                    self.assertEqual([line for line in unit if line.startswith(key + "=")],
                                     [key + "=" + value])
                self.assertIn("ReadOnlyPaths=/run", unit)
                self.assertIn("InaccessiblePaths=-/var/lib/rustsimhub/rustsimhub-v1/keys "
                              "-/var/lib/rustsimhub/rustsimhub-v1/system/ssh-host.pending", unit)
                self.assertIn("ReadOnlyPaths=-/var/lib/rustsimhub/rustsimhub-v1/system/app", unit)
                allow = [line for line in unit if line.startswith("DeviceAllow=")]
                if role == "usb-maintenance":
                    self.assertEqual(allow, ["DeviceAllow=/dev/ttyGS0 rw"])
                    self.assertNotIn("PrivateDevices=yes", unit)
                else:
                    self.assertEqual(allow, [])
                    self.assertIn("PrivateDevices=yes", unit)
        ssh = (units / "rustsimhub-ssh-prepare.service").read_text().splitlines()
        for command in ("ExecStart", "ExecReload"):
            self.assertIn(command + "=/usr/local/libexec/rustsimhub-ssh-prepare", ssh)
        self.assertIn("/usr/local/libexec/rustsimhub-state-check --system-writer", SCRIPT.read_text())
        self.assertNotIn("/usr/local/libexec/rustsimhub-ssh-prepare", SCRIPT.read_text())

    @unittest.skipUnless(os.getenv("RSH_TEST_SYSTEMD_SANDBOX") == "1" and
                         hasattr(os, "geteuid") and os.geteuid() == 0 and
                         Path("/run/systemd/system").is_dir(), "opt-in disposable Linux systemd only")
    def test_live_unit_sandbox_with_synthetic_state(self):
        # Run just the unit security properties, never the production commands or
        # device bindings. The two transient units disappear when their probes exit.
        probe = r"""
import os, socket, subprocess, sys
from pathlib import Path
state = Path(sys.argv[1])
system = state / "system"
fields = dict(line.split(":", 1) for line in Path("/proc/self/status").read_text().splitlines())
assert os.getuid() == 0 and all(int(fields[k], 16) == 0 for k in ("CapEff", "CapBnd", "CapAmb"))
assert int(fields["Seccomp"]) == 2 and int(fields["NoNewPrivs"]) == 1
for path in ("keys", "system/ssh-access", "system/ssh-host", "system/ssh-host.pending"):
    assert not os.access(state / path / "sentinel", os.R_OK)
for path in (state, system / "app", Path("/run")):
    assert not os.access(path, os.W_OK), path
for path in ("ssh-disabled", "bluetooth-mode.next", "voble/lock"):
    (system / path).touch()
(system / "bluetooth-mode.next").replace(system / "bluetooth-mode")
assert (system / "bluetooth-mode").is_file()
try:
    socket.socket(socket.AF_INET, socket.SOCK_STREAM)
except OSError:
    pass
else:
    raise AssertionError("unexpected IP socket access")
with socket.socket(socket.AF_UNIX) as sock:
    sock.bind("\0" + sys.argv[2])
value = subprocess.check_output(["systemctl", "show", "-p", "NoNewPrivileges", "--value", sys.argv[2]])
assert value.strip() == b"yes"
"""
        with tempfile.TemporaryDirectory(dir="/var/lib", prefix="rsh-sandbox-") as tmp:
            root = Path(tmp)
            for path in ("system/app", "keys", "system/ssh-access", "system/ssh-host", "system/ssh-host.pending", "system/voble"):
                (root / path).mkdir(parents=True, mode=0o700)
                (root / path / "sentinel").touch()
            for role in ("usb-maintenance", "bluetooth-mode"):
                unit = OVERLAY / f"etc/systemd/system/rustsimhub-{role}.service"
                name = f"{root.name}-{role}.service"
                args = ["systemd-run", "--unit", name, "--pipe", "--wait", "--collect", "--quiet"]
                for line in unit.read_text().split("[Service]")[1].split("[Install]")[0].splitlines():
                    if not line or line.startswith("#") or line.split("=", 1)[0] in (
                            "Type", "ExecStart", "StandardInput", "StandardOutput", "StandardError",
                            "TTYPath", "TTYReset", "TimeoutStartSec", "Restart", "RestartSec"):
                        continue
                    self.assertIn(line.split("=", 1)[0], {
                        "User", "Group", "NoNewPrivileges", "CapabilityBoundingSet", "AmbientCapabilities",
                        "ProtectSystem", "ProtectHome", "PrivateTmp", "PrivateDevices", "ProtectClock",
                        "ProtectControlGroups", "ProtectKernelLogs", "ProtectKernelModules",
                        "ProtectKernelTunables", "DevicePolicy", "DeviceAllow", "RestrictAddressFamilies",
                        "RestrictNamespaces", "RestrictRealtime", "RestrictSUIDSGID", "LockPersonality",
                        "SystemCallFilter", "ReadWritePaths", "ReadOnlyPaths", "InaccessiblePaths",
                        "UMask", "LimitCORE", "KillMode",
                    })
                    prop = line.replace("/var/lib/rustsimhub/rustsimhub-v1", tmp)
                    args.extend(["-p", prop.replace("/dev/ttyGS0", "/dev/null")])
                result = subprocess.run([*args, "--", "/usr/bin/python3", "-IB", "-c", probe, tmp, name],
                                        timeout=15, capture_output=True, text=True, check=False)
                self.assertEqual(result.returncode, 0, role + ": " + result.stderr)

    def test_dispatch_is_bounded_and_has_no_session_requirement(self):
        # The subprocess uses pipes in place of the gadget and a temporary directory
        # in place of persistent state. No device or system service is opened.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            script = SCRIPT.read_text()
            for check in ('test "$(id -u)" = 0', 'test "$(tty <&0)" = /dev/ttyGS0',
                          'test /dev/ttyGS0 -ef /proc/self/fd/1', 'stty raw -echo -hupcl <&0',
                          '/usr/local/libexec/rustsimhub-state-check --system-writer'):
                script = script.replace(check, "true")
            script = script.replace("/var/lib/rustsimhub/rustsimhub-v1/system", str(root))
            def run(request, expected):
                fake_systemctl = '''
systemctl() {
    case "$*" in
        'start rustsimhub-ssh-prepare.service') [[ ! -e "$system/start-error" ]] ;;
        'reload rustsimhub-ssh-prepare.service') [[ ! -e "$system/reload-error" ]] ;;
        'show --property=LoadState --value ssh.socket') echo not-found ;;
        'start ssh.service') [[ ! -e "$system/ssh-error" ]] && touch "$system/ssh-started" ;;
        'stop ssh.service') rm -f "$system/ssh-started" ;;
        'is-active --quiet ssh.service') [[ -e "$system/ssh-started" ]] ;;
        *) return 1 ;;
    esac
}
'''
                isolated = script.replace("while IFS=", fake_systemctl + "\nwhile IFS=", 1)
                result = subprocess.run(["bash", "-c", isolated], input=request, text=True,
                                        capture_output=True, check=True, timeout=5)
                self.assertEqual([json.loads(line) for line in result.stdout.splitlines()], expected)

            run("RSHUSB1 IDENTIFY\n", [{"ok": True, "protocol": 1, "product": "RustSimHub",
                                        "role": "local-administrator"}])
            run("RSHUSB1 SSH_ON\n", [{"ok": True, "ssh_enabled": True, "ssh_running": True}])
            run("RSHUSB1 SSH_OFF\n", [{"ok": True, "ssh_enabled": False, "ssh_running": False}])
            self.assertTrue((root / "ssh-disabled").is_file())
            for marker, failure in (("start-error", "ssh_identity_unavailable"),
                                    ("reload-error", "ssh_identity_unavailable"),
                                    ("ssh-error", "ssh_start_failed")):
                (root / marker).touch()
                run("RSHUSB1 SSH_ON\n", [{"ok": False, "error": failure}])
                self.assertTrue((root / "ssh-disabled").is_file())
                self.assertFalse((root / "ssh-started").exists())
                (root / marker).unlink()
            run("X" * 120 + "RSHUSB1 SSH_ON\nRSHUSB1 SSH_STATUS\n", [
                {"ok": False, "error": "invalid_request"},
                {"ok": True, "ssh_enabled": False, "ssh_running": False},
            ])
            run("RSHUSB1 SSH_ON extra\n", [{"ok": False, "error": "invalid_request"}])
            run("RSHUSB1 SSH_ON\n", [{"ok": True, "ssh_enabled": True, "ssh_running": True}])
            self.assertFalse((root / "ssh-disabled").exists())


if __name__ == "__main__":
    unittest.main()
