# SPDX-License-Identifier: AGPL-3.0-only
"""Private fixture for run_product_process.sh. All paths are inside tmpfs."""
from contextlib import contextmanager
import os
from pathlib import Path
import select
import signal
import socket
import struct
import subprocess
import sys
import time


FLAG = Path("/ble.enabled")
TARGET = Path("/run/rustsimhub-ble.enabled")
CORE = Path("/run/rustsimhub/recovery/core.sock")
EVENTS = CORE.with_name("events.sock")
BUS = Path("/run/dbus/system_bus_socket")
ADDRESS = "unix:path=" + str(BUS)
WORKER = ["/worker", "--serve-fixed-candidate"]
TEST = ("bluez_backend::tests::product_driver::process::"
        "installed_worker_retires_sources_on_exit_crash_and_owner_change")
FAILURE = b"explicit BLE recovery candidate stopped; cleanup may require inspection\n"


@contextmanager
def child(args, uid=1002, *, capture=False):
    command = ["setpriv", "--reuid=" + str(uid), "--regid=1002", "--clear-groups",
               "--bounding-set=-all", "--inh-caps=-all", "--ambient-caps=-all",
               "--no-new-privs", *args]
    env = {"PATH": "/usr/bin:/bin", "HOME": "/tmp", "DBUS_SYSTEM_BUS_ADDRESS": ADDRESS}
    output = subprocess.PIPE if capture else None
    with subprocess.Popen(command, env=env, stdin=subprocess.DEVNULL,
                          stdout=output, stderr=output) as process:
        try:
            yield process
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=2)


@contextmanager
def listener(path, *, owner=None):
    with socket.socket(socket.AF_UNIX) as server:
        server.bind(str(path))
        try:
            if owner is not None:
                os.chown(path, owner, 1002)
            path.chmod(0o660)
            server.listen(1)
            server.settimeout(8)
            yield server
        finally:
            path.unlink()


@contextmanager
def mapped(case):
    FLAG.write_bytes(b"off" if case == "content" else b"")
    FLAG.chmod(0o620 if case == "permissive" else 0o600)
    if case == "wrong-owner":
        os.chown(FLAG, 1002, 1002)
    subprocess.run(["mount", "--bind", FLAG, TARGET], check=True, timeout=2)
    try:
        subprocess.run(["mount", "-o", "remount,bind,ro", TARGET], check=True, timeout=2)
        yield
    finally:
        subprocess.run(["umount", TARGET], check=True, timeout=2)
        FLAG.unlink(missing_ok=True)


def activation_cases():
    with listener(CORE, owner=1001) as core, listener(BUS, owner=1002) as bus:
        def reject():
            with child(WORKER, capture=True) as worker:
                assert worker.communicate(timeout=2) == (b"", FAILURE)
                assert worker.returncode == 1
            assert not select.select([core, bus], [], [], 0.02)[0]

        reject()
        TARGET.touch()
        reject()
        for case in ("wrong-owner", "permissive", "content"):
            with mapped(case):
                reject()
        for case in ("unlink", "rename", "replace", "term", "timeout"):
            with mapped(case), child(WORKER, capture=True) as worker:
                with bus.accept()[0] as handshake:
                    handshake.settimeout(2)
                    assert handshake.recv(1024)
                    if case == "unlink":
                        FLAG.unlink()
                        assert TARGET.stat().st_nlink == 0
                    elif case == "rename":
                        FLAG.rename("/withdrawn")
                    elif case == "replace":
                        Path("/replacement").touch()
                        Path("/replacement").replace(FLAG)
                    elif case == "term":
                        worker.send_signal(signal.SIGTERM)
                    timed = case == "timeout"
                    assert worker.communicate(timeout=7 if timed else 2) == (b"", FAILURE if timed else b"")
                    assert worker.returncode == int(timed)
                    assert not select.select([core, bus], [], [], 0.02)[0]
    print("10 activation and stalled handshake cases passed", flush=True)


def peer(connection):
    connection.settimeout(6)
    pid, uid, gid = struct.unpack("3i", connection.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
    assert pid > 1 and uid == gid == 1002
    return pid


def synthetic_core():
    # A real, separate UID listens. Only opaque synthetic bytes are exchanged.
    assert os.geteuid() == 1001 and os.getegid() == 1002
    with listener(CORE) as core, listener(EVENTS) as events, events.accept()[0] as control:
        workers = {peer(control)}
        for epoch in range(4):
            with core.accept()[0] as conn:
                pid = peer(conn)
                assert pid not in workers
                workers.add(pid)
                for seq in range(1, 6):
                    kind = 1 if seq <= 3 else 2
                    expected = bytes([0, 0, 0, 5, 1, kind]) + b"abc"
                    received = bytearray()
                    while len(received) < len(expected):
                        part = conn.recv(len(expected) - len(received))
                        assert part
                        received.extend(part)
                    assert received == expected
                    if seq < 5:
                        conn.sendall(bytes([0, 0, 0, 3, 1, kind, epoch * 16 + seq]))
                control.sendall(b"P")
                assert conn.recv(1) == b""
                try:
                    conn.sendall(b"late")
                except (BrokenPipeError, ConnectionResetError):
                    pass
                else:
                    raise AssertionError("retired Core descriptor was still writable")
                control.sendall(b"E")
        assert not select.select([core], [], [], 0.1)[0]


def ready(process, path):
    deadline = time.monotonic() + 4
    while not path.is_socket():
        assert process.poll() is None and time.monotonic() < deadline
        time.sleep(0.01)


def process_cases():
    config = Path("/private.conf")
    config.write_text(f"""<busconfig>
      <type>session</type><listen>{ADDRESS}</listen><auth>EXTERNAL</auth>
      <policy context="default">
        <allow user="rustsimhub-ble"/><allow own="org.bluez"/>
        <allow send_destination="*"/><allow receive_sender="*"/>
      </policy>
    </busconfig>""")
    config.chmod(0o644)
    with mapped("enabled"), child(["dbus-daemon", "--nofork", "--nopidfile",
                                   "--config-file=" + str(config)]) as daemon:
        ready(daemon, BUS)
        with child(["python3", "-IB", "/fixture.py", "core"], uid=1001) as core:
            ready(core, EVENTS)
            with child(["/test-ble", "--exact", TEST, "--ignored", "--test-threads=1"]) as driver:
                assert driver.wait(timeout=28) == 0
                assert core.wait(timeout=3) == 0
                assert daemon.poll() is None
    print("4 worker epochs passed, 4 distinct Core peers retired", flush=True)


if __name__ == "__main__":
    if (not __debug__ or not Path("/.isolated-ble-process").is_file()
            or [name for _, name in socket.if_nameindex()] != ["lo"]):
        raise SystemExit("requires run_product_process.sh")
    if sys.argv[1:] == ["core"]:
        synthetic_core()
    elif os.getpid() == 1 and os.geteuid() == 0 and len(sys.argv) == 1:
        activation_cases()
        process_cases()
    else:
        raise SystemExit("unexpected fixture role")
