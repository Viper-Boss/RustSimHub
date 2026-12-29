# SPDX-License-Identifier: AGPL-3.0-only
"""Run production shell logic in temporary namespaces with synthetic mounts and D-Bus."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

OVERLAY = Path(__file__).resolve().parents[2] / "firmware/system/overlay"
SCRIPT = (OVERLAY / "usr/local/libexec/rustsimhub-device-health").read_text()
UNITS = OVERLAY / "etc/systemd/system"
STARTED = "39f53479d3a045ac8e11786248231fbf"
STOPPING = "de5b426a63be47a7b6ac3eaac82e2f6f"
STOPPED = "9d1aaa27d60140bd96365438aad20286"


def journal(entries):
    return "".join(f"__MONOTONIC_TIMESTAMP={ts * 1000000}\nUNIT={unit}\nMESSAGE_ID={event}\n\n"
                   for ts, unit, event in entries)


class DeviceHealthTests(unittest.TestCase):
    def setUp(self):
        td = tempfile.TemporaryDirectory()
        self.addCleanup(td.cleanup)
        self.root = b = Path(td.name)
        self.run_dir = b / "run/rustsimhub/health"
        self.run_dir.mkdir(parents=True)
        self.run_dir.chmod(0o755)
        self.run_dir.parent.chmod(0o755)
        (b/"systemd").mkdir()
        self.system = b / "base/rustsimhub-v1/system"
        self.system.mkdir(parents=True)
        (self.system/"installation.complete").touch()
        (b/"slot").write_text("A 23 stable\n")
        (b/"slot").chmod(0o600)
        (b/"uptime").write_text("125.34 100.2\n")
        (b/"journal").touch()
        (b/"sys/class/net/usb0").mkdir(parents=True)
        (b/"mmc/device").mkdir(parents=True)
        (b/"mmc/stat").write_text("1 2 3 4 5 6 1048576 8\n")
        (b/"mmc/device/life_time").write_text("0x02 0x08\n")
        (b/"mmc/device/pre_eol_info").write_text("0x01\n")
        for i, (name, directory) in enumerate([
                ("A", "rootfs"), ("CONFIG", "base"), ("APPS", "base/rustsimhub-v1/system/app"),
                ("RECORDS", "base/rustsimhub-v1/core/state"), ("KEYS", "base/rustsimhub-v1/keys"),
                ("ABUSE", "base/rustsimhub-v1/abuse"), ("AUDIO", "base/rustsimhub-v1/recordings")]):
            node = b / f"mmc/mmcblk0p{i}"
            node.mkdir()
            (node/"uevent").write_text(f"PARTNAME=RSH_{name}\n")
            (node/"dev").write_text(f"179:{i}\n")
            (b/directory).mkdir(exist_ok=True, parents=True)
            (b/directory/"mount").write_text(f"179:{i} ext4 rw,nodev\n")
        (self.system/"app/versions").mkdir()
        source = SCRIPT[:SCRIPT.index("[[ $# == 1")]
        for old, new in [
                ("/opt/rustsimhub/versions", str(self.system/"app/versions")),
                ("/opt/rustsimhub", str(b/"opt")),
                ("/etc/tmpfiles.d", str(b/"tmpfiles")), ("/etc/systemd/system", str(b/"systemd")),
                ("/sys/class/block/mmcblk0", str(b/"mmc")), ("/sys/", str(b/"sys")+"/"),
                ("/var/lib/rustsimhub", str(b/"base")), ("/run/initramfs/rustsimhub-ab-boot", str(b/"slot")),
                ("/run/rustsimhub", str(b/"run/rustsimhub")), ("/proc/uptime", str(b/"uptime")),
                ("RSH_A|RSH_B) dir=/ ;;", f"RSH_A|RSH_B) dir={b}/rootfs ;;"),
                ("0:0:755", f"{os.getuid()}:{os.getgid()}:755"),
                ("0:0:600:1", f"{os.getuid()}:{os.getgid()}:600:1"),
                ("^0:0:(", f"^{os.getuid()}:{os.getgid()}:(")]:
            source = source.replace(old, new)
        self.helpers = source + r'''
timeout() {
    case "$2" in
        journalctl)
            if [[ $* == *"_SYSTEMD_UNIT="* ]]; then
                echo 'shutdown_sample seconds=35 pid1_wait=io'
                echo 'not-for-report'
            else
                cat journal
            fi ;;
        mmcli) echo "$voice_calls" ;;
        *) return 99 ;;
    esac
}
findmnt() { cat "$3/mount"; }
ctl() {
    case "$*" in
        "show -p ActiveState --value $sidecar") echo failed ;;
        "show -p ActiveState --value rustsimhub-web-update.service") echo "$updater" ;;
        "show -p ActiveState --value "*) echo inactive ;;
        "show -p DefaultDependencies "*) echo no ;;
        "show -p Before "*) echo "$before" ;;
        "is-active --quiet rustsimhub-core.service") test "$core" = active ;;
        "is-active "*|"is-enabled "*) return 0 ;;
        "is-system-running") echo degraded; return 1 ;;
        "start "*) echo "$*" >> jobs; test "$accepted" = yes ;;
        *) exit 95 ;;
    esac
}
'''

    def shell(self, action, expect=0, **extra):
        env = dict(sidecar="none", before="local-fs.target", core="active",
                   voice_calls="No calls were found", updater="inactive", accepted="yes")
        result = subprocess.run(["bash", "-c", self.helpers + action], env={**env, **extra},
                                text=True, cwd=self.root, capture_output=True, timeout=10)
        self.assertEqual(result.returncode, expect, result.stderr)
        return result.stdout

    def sample(self, **env):
        self.shell("sample", **env)
        status = self.run_dir/"status.json"
        self.assertEqual(status.stat().st_mode & 0o777, 0o644)
        return json.loads(status.read_text())

    @unittest.skipUnless(os.name == "posix", "requires directory flock")
    def test_update_window_skips_sample_then_resumes(self):
        import fcntl
        fd = os.open(self.run_dir, os.O_RDONLY | os.O_DIRECTORY)
        try:
            fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
            self.shell("sample")
            self.assertFalse((self.run_dir / "status.json").exists())
        finally:
            os.close(fd)
        self.assertEqual(self.sample()["boot"], "ok")

    def test_modem_journal_is_filtered_and_deduplicated(self):
        (self.root/"radio").write_text("""
[   11.678] remoteproc remoteproc1: remote processor 4080000.remoteproc is now up
[   13.001] wlan0: associated
[   36.002] remoteproc remoteproc0: crash detected in a21b000.wcnss: type fatal error
[   37.010] qcom-q6v5-mss 4080000.remoteproc: fatal error received: sys_m.c:603 THIS IS INTENTIONAL RESET private
[   37.010] remoteproc remoteproc1: crash detected in 4080000.remoteproc: type fatal error
[   41.014] remoteproc remoteproc1: remote processor 4080000.remoteproc is now up
""")
        summary = json.loads(self.shell("radio_summary < radio"))
        self.assertEqual(summary, dict(modem=11, wifi=13, reason="intentional", last=37, recovery=4, resets=1))
        with (self.root/"radio").open("a") as f:
            f.write("[   80.120] remoteproc remoteproc1: crash detected in 4080000.remoteproc: type watchdog bite\n")
        self.assertEqual(json.loads(self.shell("radio_summary < radio")), dict(
            modem=11, wifi=13, reason="watchdog", last=80, recovery=None, resets=2))
        (self.root/"radio").write_text("[   37.121] remoteproc remoteproc1: crash detected in unrelated\n")
        self.assertEqual(self.shell("radio_summary < radio"), "")

    def test_nominal_and_unknown_lifetime(self):
        report = self.sample()
        self.assertGreater(report["free_mb"], 0)
        self.assertEqual(report, {
            "schema": 1, "boot": "ok", "storage": "ok", "life_time_a": 2, "life_time_b": 8,
            "pre_eol": 1, "free_mb": report["free_mb"], "write_mb": 512, "read_only": False,
            "io_errors": 0, "last_shutdown": "unknown", "shutdown_seconds": 0, "blocked_unit": "unknown",
            "recovery": "idle", "attempts": 0,
        })
        (self.root/"mmc/device/life_time").write_text("0x00 0xff\n")
        (self.root/"mmc/device/pre_eol_info").unlink()
        self.assertEqual(self.sample()["storage"], "unknown")
        (self.root/"mmc/device/pre_eol_info").write_text("0x02\n")
        self.assertEqual(self.sample()["storage"], "warning")
        (self.root/"mmc/device/pre_eol_info").write_text("0x03\n")
        self.assertEqual(self.sample()["storage"], "critical")

    def test_partition_mismatch_read_only_and_ext4_errors(self):
        self.assertEqual(self.sample(before="shutdown.target")["boot"], "critical")
        self.assertEqual(self.sample(core="inactive")["boot"], "degraded")
        (self.root/"tmpfiles").mkdir()
        web = self.root/"tmpfiles/rustsimhub-web-update.conf"
        web.touch()
        self.assertEqual(self.sample()["boot"], "critical")
        web.unlink()
        (self.system/"app/mount").write_text("179:2 ext4 ro,nodev\n")
        report = self.sample()
        self.assertTrue(report["read_only"])
        self.assertEqual(report["boot"], "critical")
        (self.system/"app/mount").write_text("179:2 ext4 rw,nodev\n")
        errors = self.root/"sys/fs/ext4/mmcblk0p2/errors_count"
        errors.parent.mkdir(parents=True)
        errors.write_text("7\n")
        self.assertEqual(self.sample()["io_errors"], 7)
        self.assertEqual(self.sample()["storage"], "critical")
        (self.root/"mmc/mmcblk0p2/dev").write_text("179:66\n")
        self.assertEqual(self.sample()["boot"], "critical")

    def test_safe_recovery_budget_and_failed_dispatch(self):
        def tick(**kw):
            return self.sample(sidecar="rustsimhub-usb-dhcp.service", **kw)["recovery"]
        self.assertEqual(tick(), "waiting")
        self.assertEqual(tick(voice_calls="active"), "blocked")
        self.assertEqual(tick(voice_calls="can't query"), "blocked")
        self.assertEqual(tick(updater="active"), "blocked")
        self.assertEqual(tick(core="inactive"), "blocked")
        (self.root/"slot").write_text("A 12 trial\n")
        self.assertEqual(tick(), "blocked")
        self.assertFalse((self.root/"jobs").exists())
        (self.root/"slot").write_text("A 12 stable\n")
        self.assertEqual(tick(), "network")
        self.assertEqual(tick(), "backoff")
        for now in (500, 900):
            (self.root/"uptime").write_text(str(now)+".01 1\n")
            self.assertEqual(tick(), "waiting")
            self.assertEqual(tick(accepted="no"), "blocked")
        (self.root/"uptime").write_text("999999.10 2\n")
        self.assertEqual(tick(), "backoff")
        self.assertEqual((self.root/"jobs").read_text().splitlines(),
                         ["start --no-block --job-mode=fail rustsimhub-usb-dhcp.service"]*3)
        self.assertEqual(self.sample()["attempts"], 3)

    def test_discovery_recovery_and_maintenance_interlock(self):
        target = "rustsimhub-status-led.service"
        self.assertEqual(self.sample(sidecar=target)["recovery"], "waiting")
        guard = self.root/"run/rustsimhub/maintenance"
        guard.touch()
        self.assertEqual(self.sample(sidecar=target)["recovery"], "blocked")
        guard.unlink()
        self.assertEqual(self.sample(sidecar=target)["recovery"], "service")
        self.assertEqual((self.root/"jobs").read_text(),
                         "start --no-block --job-mode=fail rustsimhub-status-led.service\n")

    def test_reserved_files_and_startup_guard(self):
        other = self.root/"untouched"
        other.write_text("blocked")
        link = self.run_dir/"status.tmp"
        link.symlink_to(other)
        self.shell("sample", expect=1)
        link.unlink()
        os.link(other, link)
        self.shell("sample", expect=1)
        link.unlink()
        self.assertEqual(other.read_text(), "blocked")
        (self.root/"uptime").write_text("45.2 1\n")
        target = "rustsimhub-mdns.service"
        self.assertEqual(self.sample(sidecar=target)["recovery"], "waiting")
        self.assertEqual(self.sample(sidecar=target)["recovery"], "blocked")
        self.assertFalse((self.root/"jobs").exists())

    def test_shutdown_metadata_only(self):
        start = [(15, "ssh.service", STOPPING), (17, "ssh.service", STOPPED),
                 (455, "multi-user.target", STOPPED), (456, "serial-getty@ttyMSM0.service", STOPPING)]
        for extra, want in [
            ([(457, "reboot.target", STARTED)], "normal 2 unknown"),
            ([(487, "serial-getty@ttyMSM0.service", STOPPED), (500, "poweroff.target", STARTED)],
             "slow 45 serial-getty@ttyMSM0.service"),
            ([(460, "private-string.service", STOPPING), (763, "cron.service", STOPPED)],
             "incomplete 308 serial-getty@ttyMSM0.service"),
        ]:
            (self.root/"journal").write_text(journal(start + extra))
            self.assertEqual(self.shell("shutdown_summary < journal").strip(), want)
        self.assertNotIn("private-string", json.dumps(self.sample()))
        self.assertEqual((self.run_dir/"shutdown-ms").read_text(),
                         "serial-getty@ttyMSM0.service 307000 incomplete\n")
        self.assertEqual((self.run_dir/"shutdown-wait").read_text(),
                         "shutdown_sample seconds=35 pid1_wait=io\n")

    def test_systemd_transaction(self):
        names = ["rustsimhub-device-health.service", "rustsimhub-device-health.timer",
                 "rustsimhub-shutdown-watch.service"]
        for name in names:
            body = (UNITS/name).read_text().replace("/usr/local/libexec/rustsimhub-device-health", "/bin/true")
            (self.root/name).write_text(body)
        check = subprocess.run(["systemd-analyze", "verify", "--man=no", "--generators=no",
                                *(str(self.root/name) for name in names)], capture_output=True, text=True,
                               env=dict(os.environ, SYSTEMD_UNIT_PATH=str(self.root)+":"), timeout=12)
        self.assertEqual(check.returncode, 0, check.stderr)
        self.assertNotIn("ordering cycle", check.stderr.lower())
        self.assertIn("DefaultDependencies=no", (self.root/names[-1]).read_text())
        self.assertNotIn("systemctl reboot", SCRIPT)
