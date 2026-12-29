# SPDX-License-Identifier: AGPL-3.0-only
"""Check the packaged recovery unit. No system bus or live system manager."""
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


SYSTEM = Path(__file__).resolve().parents[1]
PROFILE = SYSTEM / "product-profiles"
OVERLAY = SYSTEM / "overlay/etc/systemd/system"
NAME = "rustsimhub-ble-recovery.service"
FLAG = "/var/lib/rustsimhub/rustsimhub-v1/system/product/ble.enabled"
PROGRAM = "/usr/libexec/rustsimhub/product/rustsimhub-ble-recovery"


class ProductService(unittest.TestCase):
    def setUp(self):
        self.lines = [line.strip() for line in (PROFILE / NAME).read_text().splitlines()
                      if line.strip() and not line.strip().startswith("#")]

    def test_only_explicit_start_and_existing_providers(self):
        self.assertNotIn("[Install]", self.lines)
        self.assertFalse(any(line.startswith(("Wants=", "Requires=", "BindsTo=", "OnFailure="))
                             for line in self.lines))
        self.assertIn("Requisite=rustsimhub-core.service bluetooth.service", self.lines)
        self.assertIn("StopPropagatedFrom=rustsimhub-core.service bluetooth.service", self.lines)
        self.assertIn("ConditionPathExists=" + FLAG, self.lines)
        self.assertIn("ConditionPathIsSymbolicLink=!" + FLAG, self.lines)
        self.assertIn("ConditionPathExists=/sys/class/bluetooth/hci0", self.lines)
        self.assertIn("ConditionPathExists=/run/rustsimhub/recovery/core.sock", self.lines)
        self.assertIn("BindReadOnlyPaths=" + FLAG + ":/run/rustsimhub-ble.enabled", self.lines)
        self.assertFalse((OVERLAY / NAME).exists())
        for path in (OVERLAY / "rustsimhub-core.service", OVERLAY / "rustsimhub-app.target",
                     PROFILE / "50-product-profile.conf"):
            for token in ("bluetooth.service", NAME, "ble.enabled", "/sys/class/bluetooth"):
                self.assertNotIn(token, path.read_text())

    def test_only_one_unprivileged_entry_with_resource_caps(self):
        expected = {
            "User": "rustsimhub-ble", "Group": "rustsimhub-ble", "SupplementaryGroups": "",
            "CapabilityBoundingSet": "", "AmbientCapabilities": "", "DevicePolicy": "closed",
            "RestrictAddressFamilies": "AF_UNIX", "ProtectSystem": "strict", "Restart": "no",
            "LimitNOFILE": "128", "TasksMax": "16", "MemoryMax": "48M", "CPUQuota": "10%",
            "StartLimitIntervalSec": "60", "StartLimitBurst": "3", "RuntimeMaxSec": "600",
            "TimeoutStopSec": "8", "KillMode": "control-group", "LimitCORE": "0",
        }
        for key in ("PrivateDevices", "PrivateNetwork", "NoNewPrivileges", "PrivateIPC",
                    "ProtectHome", "RestrictSUIDSGID", "RestrictNamespaces", "SendSIGKILL"):
            expected[key] = "yes"
        for key, value in expected.items():
            self.assertEqual([line for line in self.lines if line.startswith(key + "=")],
                             [key + "=" + value])
        self.assertEqual([line for line in self.lines if line.startswith("Exec")],
                         ["ExecStart=" + PROGRAM + " --serve-fixed-candidate"])

    @unittest.skipUnless(shutil.which("systemd-analyze"), "requires offline systemd parser")
    def test_actual_product_unit_verifies_in_an_empty_root(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            units = root / "etc/systemd/system"
            units.mkdir(parents=True)
            (root / "etc/os-release").write_text("ID=synthetic\n")
            executable = root / PROGRAM[1:]
            executable.parent.mkdir(parents=True)
            executable.write_text("#!/bin/sh\nexit 1\n")
            executable.chmod(0o755)
            stub = "[Unit]\nDescription=Offline dependency\nDefaultDependencies=no\n"
            for name in ("basic.target", "sysinit.target", "shutdown.target", "rustsimhub-app.target"):
                (units / name).write_text(stub)
            for name in ("bluetooth.service", "dbus.service", "rustsimhub-core.service"):
                (units / name).write_text(stub + "[Service]\nExecStart=" + PROGRAM + "\n")
            shutil.copyfile(PROFILE / NAME, units / NAME)
            result = subprocess.run(["systemd-analyze", "--root=" + tmp, "--man=no", "verify", NAME],
                                    capture_output=True, timeout=8, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            for warning in ("Unknown", "Failed to parse", "Ignoring"):
                self.assertNotIn(warning, result.stderr)


if __name__ == "__main__":
    unittest.main()
