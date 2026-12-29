#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Private NetworkManager keyfile fixture for the opt-in Rust integration test."""

from contextlib import ExitStack
import os
from pathlib import Path
import subprocess
import sys
import sysconfig
import time


def launch(binary, station=False):
    if os.getuid() == 0 or os.getuid() != os.geteuid():
        raise RuntimeError("run the outer test as an ordinary user")
    options = [
        "unshare", "--user", "--map-root-user", "--net",
        "bwrap", "--die-with-parent", "--new-session",
        "--unshare-pid", "--unshare-ipc", "--unshare-uts",
        "--clearenv", "--setenv", "PATH", "/usr/bin:/usr/sbin:/bin:/sbin",
        "--setenv", "HOME", "/tmp", "--setenv", "LANG", "C.UTF-8",
        "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
        "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
        "--symlink", "usr/sbin", "/sbin", "--proc", "/proc", "--dev", "/dev",
        "--tmpfs", "/tmp", "--tmpfs", "/run", "--tmpfs", "/var", "--tmpfs", "/etc",
        "--dir", "/sys", "--ro-bind", str(Path(__file__).resolve()), "/fixture.py",
        "--ro-bind", str(Path(binary).resolve(strict=True)), "/rsh-wifi-check",
        "--cap-drop", "ALL", "--cap-add", "CAP_NET_ADMIN", "--cap-add", "CAP_SETUID",
        "--cap-add", "CAP_SETGID", "--cap-add", "CAP_CHOWN",
    ]
    # Optional unpacked Debian packages, never the caller's /etc or /run.
    root = os.environ.get("RSH_TEST_NETWORK_MANAGER_ROOT")
    if root:
        lib = sysconfig.get_config_var("MULTIARCH")
        options += ["--ro-bind", str((Path(root) / "usr").resolve(strict=True)), "/nm",
                    "--setenv", "LD_LIBRARY_PATH", "/nm/lib/" + lib]
    if station:
        options += ["--setenv", "RSH_STATION_RESTART", "1"]
    options += ["/usr/bin/python3", "-I", "/fixture.py",
                os.readlink("/proc/self/ns/net"), os.readlink("/proc/self/ns/user")]
    subprocess.run(options, check=True, timeout=35)


def start(stack, *args):
    proc = subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)

    def stop():
        proc.terminate()
        try:
            proc.wait(timeout=2)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()

    stack.callback(stop)
    return proc


def wait_for(proc, ready):
    for _ in range(100):
        if proc.poll() is not None:
            raise RuntimeError("fixture process exited unexpectedly")
        if ready():
            return
        time.sleep(0.05)
    raise TimeoutError("fixture did not start")


def inside(parent_net, parent_user):
    if (os.geteuid() != 0 or os.readlink("/proc/self/ns/net") == parent_net
            or os.readlink("/proc/self/ns/user") == parent_user
            or not Path("/rsh-wifi-check").is_file() or any(Path("/etc").iterdir())
            or any(Path("/run").iterdir()) or any(Path("/sys").iterdir())):
        raise RuntimeError("requires an empty, namespaced fixture")
    import dbus
    Path("/etc/passwd").write_text("root:x:0:0:root:/root:/bin/sh\n")
    Path("/etc/group").write_text("root:x:0:\n")
    Path("/etc/machine-id").write_text("ce743a8294d545d7955d6b615d100000\n")
    Path("/etc/NetworkManager/system-connections").mkdir(parents=True, mode=0o700)
    conf = Path("/etc/NetworkManager/NetworkManager.conf")
    conf.write_text("[main]\nplugins=keyfile\ndns=none\nrc-manager=unmanaged\n"
                    "auth-polkit=false\nno-auto-default=*\n[connectivity]\nenabled=false\n")
    bus_address = "unix:path=/run/rsh-wifi.bus"
    Path("/etc/bus.conf").write_text(
        f'<busconfig><type>system</type><listen>{bus_address}</listen><auth>EXTERNAL</auth>'
        '<policy context="default"><allow user="root"/><allow own="*"/>'
        '<allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>')
    os.environ["DBUS_SYSTEM_BUS_ADDRESS"] = bus_address
    with ExitStack() as stack:
        proc = start(stack, "/usr/bin/dbus-daemon", "--nofork", "--config-file=/etc/bus.conf")
        wait_for(proc, Path("/run/rsh-wifi.bus").is_socket)
        bus = dbus.bus.BusConnection(bus_address)
        name = "org.freedesktop.NetworkManager"
        binary = "/nm/sbin/NetworkManager" if Path("/nm").exists() else "/usr/sbin/NetworkManager"
        if os.environ.get("RSH_STATION_RESTART") == "1":
            Path("/run/rsh-wifi-lab").write_text("isolated")
            owners = set()
            for phase in ("write", "restart", "verify"):
                with ExitStack() as service:
                    daemon = start(service, binary, "--no-daemon", "--log-level=WARN", f"--config={conf}")
                    wait_for(daemon, lambda: bus.name_has_owner(name))
                    owner = bus.get_name_owner(name)
                    if owner in owners:
                        raise RuntimeError("old NetworkManager owner")
                    owners.add(owner)
                    obj = bus.get_object(name, "/org/freedesktop/NetworkManager")
                    print("NetworkManager", obj.Get(name, "Version", dbus_interface=dbus.PROPERTIES_IFACE),
                          phase, flush=True)
                    subprocess.run(["/rsh-wifi-check", "--ignored", "station_commit_real_nm_restart",
                                    "--nocapture", "--test-threads=1"], check=True, timeout=8,
                                   env=dict(os.environ, RSH_STATION_PHASE=phase))
                    if Path("/run/rsh-wifi-ok").read_text() != phase:
                        raise RuntimeError("no completed station phase")
                wait_for(proc, lambda: not bus.name_has_owner(name))
            return
        daemon = start(stack, binary, "--no-daemon", "--log-level=WARN", f"--config={conf}")
        wait_for(daemon, lambda: bus.name_has_owner(name))
        obj = bus.get_object(name, "/org/freedesktop/NetworkManager")
        print("NetworkManager", obj.Get(name, "Version", dbus_interface=dbus.PROPERTIES_IFACE), flush=True)
        Path("/run/rsh-wifi-lab").write_text("isolated")
        subprocess.run(["/rsh-wifi-check", "--ignored", "wifi_profiles_real_nm_retains_psk",
                        "--nocapture", "--test-threads=1"], check=True, timeout=15)
        if Path("/run/rsh-wifi-ok").read_bytes() != b"passed":
            raise RuntimeError("no completed inner test")


if __name__ == "__main__":
    if Path(__file__) == Path("/fixture.py") and len(sys.argv) == 3:
        inside(*sys.argv[1:])
    elif len(sys.argv) == 2:
        launch(sys.argv[1])
    elif len(sys.argv) == 3 and sys.argv[1] == "--station-commit":
        launch(sys.argv[2], station=True)
    else:
        raise SystemExit("Run the ignored Wi-Fi preference test with Cargo.")
