# SPDX-License-Identifier: AGPL-3.0-only
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

UNIT = (Path(__file__).resolve().parents[2] / "firmware/system/overlay/etc/systemd"
        / "system/rustsimhub-sim-pin.service")
STATE = "/var/lib/rustsimhub/rustsimhub-v1"


class SimPinSandboxTests(unittest.TestCase):
    def test_pin_directory_can_be_created_but_firmware_and_keys_are_protected(self):
        lines = UNIT.read_text().splitlines()
        for key, value in {
            "User": "root", "NoNewPrivileges": "yes", "CapabilityBoundingSet": "",
            "AmbientCapabilities": "", "ProtectSystem": "strict", "UMask": "0077",
            "ReadWritePaths": STATE + "/system",
            "ReadOnlyPaths": "-" + STATE + "/system/app",
            "InaccessiblePaths": "-" + STATE + "/keys",
            "BindReadOnlyPaths": "/run/rustsimhub-app/selected:/opt/rustsimhub/selected",
        }.items():
            self.assertEqual([line for line in lines if line.startswith(key + "=")],
                             [key + "=" + value])

    @unittest.skipUnless(os.getenv("RSH_TEST_SYSTEMD_SANDBOX") == "1" and
                         hasattr(os, "geteuid") and os.geteuid() == 0 and
                         Path("/run/systemd/system").is_dir(), "opt-in disposable Linux systemd only")
    def test_live_first_boot_and_restart_on_synthetic_state(self):
        # Use only disposable fixtures. Never start the SIM broker or attach a modem.
        probe = r"""
import errno, fcntl, os, sys
from pathlib import Path

root = Path(sys.argv[1])
system = root / "system"
pin = system / "sim-pin"
assert os.geteuid() == 0
for path in (system / "app", root / "selected"):
    assert (path / "fixture").read_bytes() == b"firmware"
    try:
        (path / "write-test").touch()
    except OSError as e:
        assert e.errno == errno.EROFS
    else:
        raise AssertionError(path)
try:
    (root / "keys/fixture").read_bytes()
except PermissionError:
    pass
else:
    raise AssertionError("readable key directory")

if sys.argv[2] == "first":
    pin.mkdir(mode=0o700)
    parent_fd = os.open(system, os.O_DIRECTORY)
    os.fsync(parent_fd)
    os.close(parent_fd)
assert pin.stat().st_mode & 0o777 == 0o700
fd = os.open(pin, os.O_DIRECTORY | os.O_NOFOLLOW)
fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
profile = pin / "profile.json"
if sys.argv[2] == "restart":
    assert profile.read_bytes() == b"first"
tmp = pin / "profile.next"
with tmp.open("xb") as out:
    out.write(sys.argv[2].encode())
    out.flush()
    os.fsync(out.fileno())
tmp.replace(profile)
os.fsync(fd)
os.close(fd)
"""
        with tempfile.TemporaryDirectory(prefix="rsh-pin-", dir="/run") as tmp:
            root = Path(tmp)
            for path in ("system/app", "keys", "source", "selected"):
                (root / path).mkdir(parents=True, mode=0o700)
            for path in ("system/app", "source"):
                (root / path / "fixture").write_bytes(b"firmware")
            (root / "keys/fixture").write_bytes(b"synthetic")
            args = ["systemd-run", "--pipe", "--wait", "--collect", "--quiet"]
            for line in UNIT.read_text().split("[Service]")[1].splitlines():
                key = line.split("=", 1)[0]
                if key in {"Type", "ExecStart", "Restart", "RestartSec"} or not line or line.startswith("#"):
                    continue
                self.assertIn(key, {"User", "BindReadOnlyPaths", "ReadWritePaths", "ReadOnlyPaths",
                                    "InaccessiblePaths", "ProtectSystem", "ProtectHome", "PrivateTmp",
                                    "PrivateDevices", "NoNewPrivileges", "CapabilityBoundingSet",
                                    "AmbientCapabilities", "RestrictAddressFamilies", "UMask",
                                    "TasksMax", "MemoryMax", "LimitCORE"})
                if key == "BindReadOnlyPaths":
                    line = f"BindReadOnlyPaths={root}/source:{root}/selected"
                args.extend(["-p", line.replace(STATE, tmp)])
            for phase in ("first", "restart"):
                result = subprocess.run([*args, "--", "/usr/bin/python3", "-IB", "-c", probe, tmp, phase],
                                        timeout=15, capture_output=True, text=True, check=False)
                self.assertEqual(result.returncode, 0, phase + ": " + result.stderr)
                profile = root / "system/sim-pin/profile.json"
                self.assertEqual(profile.read_bytes(), phase.encode())
                self.assertEqual(profile.stat().st_mode & 0o777, 0o600)
            self.assertEqual((root / "keys/fixture").read_bytes(), b"synthetic")
