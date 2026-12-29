#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Exercise production ARM64 Core, Edge and simhubctl on a private loopback.

Usage: python3 tools/test-arm-console-isolated.py PATH_TO_UNPACKED_PROGRAMS
Requires unprivileged Bubblewrap, qemu-aarch64, /usr/aarch64-linux-gnu and
/usr/bin/python3. No installed services, development fixtures or saved keys.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import http.client
import json
import os
from pathlib import Path
import re
import select
import socket
import ssl
import subprocess
import sys
from threading import Barrier
import time

CORE, EDGE, CTL = "rustsimhub-core", "rustsimhub-edge", "simhubctl"
HOST, PORT = "127.0.0.1", 18443
ORIGIN = f"https://{HOST}:{PORT}"
CLIENT = Path("/tmp/client")
SCRIPT = Path("/console-check.py")
EMPTY = {"name": "", "color": "auto"}


def launch(folder):
    if not sys.platform.startswith("linux") or not os.getuid() or os.getuid() != os.geteuid():
        raise SystemExit("Run as an ordinary Linux user.")
    here = Path(__file__).resolve()
    args = [
        "bwrap", "--die-with-parent", "--new-session", "--unshare-user", "--unshare-net",
        "--unshare-pid", "--unshare-ipc", "--unshare-uts", "--clearenv", "--cap-drop", "ALL",
        "--setenv", "PATH", "/usr/bin:/bin", "--setenv", "HOME", "/tmp",
        "--setenv", "LANG", "C.UTF-8", "--setenv", "DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/run/offline.bus",
        "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin", "--symlink", "usr/lib", "/lib",
        "--symlink", "usr/lib64", "/lib64", "--proc", "/proc", "--dev", "/dev",
        "--tmpfs", "/tmp", "--tmpfs", "/run", "--tmpfs", "/var", "--dir", "/etc",
        "--chdir", "/tmp", "--ro-bind", here, SCRIPT,
        "--ro-bind", here.parents[1] / "crates/edge/src/web/workspace", "/expected",
    ]
    for binary in CORE, EDGE, CTL:
        path = folder / binary
        if path.is_symlink() or not path.is_file():
            raise SystemExit(f"Missing regular ARM64 program: {binary}")
        args.extend(["--ro-bind", path.resolve(), "/" + binary])
    subprocess.run([*args, "/usr/bin/python3", "-IB", SCRIPT], timeout=120, check=True)


def command(binary, *args):
    return ["qemu-aarch64", "-L", "/usr/aarch64-linux-gnu", "/" + binary, *args]


@contextmanager
def process(binary, *args):
    # Neither child command lines nor errors should print proofs, keys or responses.
    with subprocess.Popen(command(binary, *args), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as child:
        try:
            yield child
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    child.kill()


def run(binary, *args, data=None):
    result = subprocess.run(command(binary, *args), input=data, stdout=subprocess.PIPE,
                            stderr=subprocess.DEVNULL, timeout=10)
    if result.returncode:
        raise RuntimeError(f"{binary} {args[0]} failed")
    return json.loads(result.stdout)


def proof(challenge, purpose, pin):
    return run(CTL, "sign", CLIENT, pin, purpose, data=json.dumps(challenge).encode())


def provision(root, key):
    root.mkdir(mode=0o700)
    for name in ("state", "identity", "ipc"):
        (root / name).mkdir(mode=0o700)
    with process(CORE, "--provision-owner", root / "state", root / "identity",
                 key["public_key_hex"]) as child:
        assert select.select([child.stdout], [], [], 10)[0], "No local bootstrap challenge"
        challenge = json.loads(child.stdout.readline(65537))
        # This pin comes directly from our new, local Core, never from the network.
        pin = bytes(json.loads(bytes(challenge["transcript"]))["device_public_key"]).hex()
        reply = json.dumps(proof(challenge, "bootstrap", pin)).encode()
        output, _ = child.communicate(reply, timeout=10)
        assert child.returncode == 0 and json.loads(output)["owner_initialized"]
    run(EDGE, "--init-tls", root / "tls", HOST)
    (root / "edge.json").write_text(json.dumps({
        "listen": f"{HOST}:{PORT}", "origin": ORIGIN, "core_socket": str(root / "ipc/core.sock"),
        "core_uid": os.getuid(), "tls_directory": str(root / "tls"),
    }))
    return pin


class Console:
    def __init__(self, root):
        self.tls = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        self.tls.load_verify_locations(cadata=(root / "tls/cert.der").read_bytes())
        self.seq = 0

    def request(self, path, payload=None):
        conn = http.client.HTTPSConnection(HOST, PORT, timeout=7, context=self.tls)
        try:
            if payload is None:
                conn.request("GET", path)
            else:
                conn.request("POST", path, json.dumps(payload).encode(), {
                    "Origin": ORIGIN, "Content-Type": "application/json", "X-RustSimHub-Request": "2",
                })
            response = conn.getresponse()
            assert "no-store" in response.getheader("Cache-Control", "")
            if payload is None:
                assert response.getheader("Content-Security-Policy")
            return response.status, response.read()
        finally:
            conn.close()

    def rpc(self, op, *, denied=False, contended=False, **args):
        self.seq += 1
        req = {"protocol": 2, "id": f"arm-{self.seq}", "command": {"op": op, **args}}
        status, data = self.request("/api/v2", req)
        if denied and status in (401, 403):
            return
        assert status == 200, (op, status)
        answer = json.loads(data)
        assert answer["id"] == req["id"]
        result = answer["result"]
        if denied:
            assert result.get("error") in ("denied", "unauthenticated") and "badge" not in result
            return
        if contended and result.get("error") == "busy":
            assert op == "set_device_badge" and "badge" not in result
            return {"outcome": "busy"}
        assert "error" not in result, op
        return result

    def login(self, key, pin):
        public = self.rpc("identity")
        assert bytes(public["public_key"]).hex() == pin and "badge" not in public
        challenge = self.rpc("challenge", public_key=key["public_key"])
        grant = self.rpc("authenticate", challenge_id=challenge["id"],
                         signature=proof(challenge, "login", pin))
        self.token = grant["token"]
        assert len(self.token) == 64

    def read(self, expected):
        result = self.rpc("device_badge_status", token=self.token)
        assert result["badge"] == expected and result["outcome"] == "current"
        return result["revision"]

    def save(self, revision, badge, expected):
        result = self.rpc("set_device_badge", token=self.token, revision=revision, badge=badge)
        assert result["outcome"] == expected


@contextmanager
def serve(root):
    client = Console(root)
    ipc = root / "ipc/core.sock"
    with process(CORE, "--serve-observing", ipc, str(os.getuid()), root / "state", root / "identity") as core:
        deadline = time.monotonic() + 12
        while not ipc.is_socket():
            assert core.poll() is None and time.monotonic() < deadline, "Core unavailable"
            time.sleep(0.05)
        with process(EDGE, "--serve", root / "edge.json") as edge:
            deadline = time.monotonic() + 12
            while True:
                assert edge.poll() is None and time.monotonic() < deadline, "Edge unavailable"
                try:
                    status, page = client.request("/")
                    break
                except ConnectionRefusedError:
                    time.sleep(0.05)
            assert status == 200 and page == Path("/expected/index.html").read_bytes()
            yield client


def check_contention(root, left, key, pin, before, revision):
    right = Console(root)
    right.login(key, pin)
    assert left.token != right.token and right.read(before) == revision
    # Each client sends exactly one edit per round. A late peer may instead
    # see the winning revision. A busy response is never permission to replay.
    def write(client, badge, stamp, start):
        start.wait(timeout=5)
        response = client.rpc("set_device_badge", token=client.token,
                              revision=stamp, badge=badge, contended=True)
        assert response["outcome"] in ("busy", "saved", "stale")
        return response

    with ThreadPoolExecutor(max_workers=2) as pool:
        committed = 0
        for i in range(8):
            start = Barrier(2)
            drafts = [{"name": f"工作间 {i}", "color": "sky"},
                      {"name": f"客厅 {i}", "color": "teal"}]
            tasks = [pool.submit(write, client, draft, revision, start)
                     for client, draft in zip((left, right), drafts)]
            results = [task.result() for task in tasks]
            winners = [n for n, r in enumerate(results) if r["outcome"] == "saved"]
            assert len(winners) <= 1
            if winners:
                committed += 1
                before = drafts[winners[0]]
                newer = results[winners[0]]["revision"]
                assert newer != revision
                revision = newer
            else:
                assert all(r["outcome"] == "busy" for r in results)
            for result in results:
                if result["outcome"] != "busy":
                    assert result["revision"] == revision and result["badge"] == before
            assert left.read(before) == revision == right.read(before)
        assert committed
    print("PASS concurrent owner sessions, one winner at most and consistent readback")
    return before, revision


def check():
    os.umask(0o077)
    assert os.getuid() and __debug__ and Path.cwd() == Path("/tmp")
    assert {name for _, name in socket.if_nameindex()} == {"lo"}
    assert not Path("/run/dbus/system_bus_socket").exists()
    builds = [run(name, "--build-info") for name in (CORE, EDGE, CTL)]
    assert all(b["target_arch"] == "aarch64" and not b["development_fixtures"] for b in builds[:2])
    digest = builds[0]["source_archive_sha256"]
    assert isinstance(digest, str) and re.fullmatch("[0-9a-f]{64}", digest), "Missing source hash"
    assert all(b["source_archive_sha256"] == digest for b in builds), "Mismatched source builds"
    key = run(CTL, "keygen", CLIENT)
    a, b = Path("/tmp/a"), Path("/tmp/b")
    pin_a, pin_b = provision(a, key), provision(b, key)
    assert pin_a != pin_b
    label = {"name": "客厅测试机", "color": "teal"}
    with serve(a) as first:
        assets = [p for p in Path("/expected").rglob("*") if p.suffix in (".css", ".js")]
        assert Path("/expected/feature-finder.js") in assets
        for path in assets:
            url = "/workspace/" + path.relative_to("/expected").as_posix()
            assert first.request(url) == (200, path.read_bytes()), path.name
        print(f"PASS ARM64 HTTPS, homepage and {len(assets)} static assets")
        first.login(key, pin_a)
        search = {"field": "body", "term": "车票"}
        inbox = first.rpc("sms_search", token=first.token, query=search)
        assert inbox["messages"] == [] and inbox["has_more"] is False
        recent = first.rpc("calls_recent", token=first.token, limit=16)
        assert recent["number_lookup_api"] is True and recent["calls"] == []
        query = {"db_epoch": recent["cursor"]["db_epoch"],
                 "records": [{"id": "00000000-0000-4000-8000-000000000001", "line": 1}]}
        status, data = first.request("/api/v2", {
            "protocol": 2, "id": "gone", "command": {"op": "call_numbers", "token": first.token, **query},
        })
        assert status == 200 and json.loads(data)["result"] == {"ok": False, "error": "records_changed"}
        first.rpc("call_numbers", token="0"*64, denied=True, **query)
        first.rpc("sms_search", token="0"*64, denied=True, query=search)
        print("PASS ARM64 SMS search, call projection, missing record and rejected sessions")
        rev = first.read(EMPTY)
        first.save(rev, label, "saved")
        saved = first.read(label)
        assert rev != saved
        first.save(rev, EMPTY, "stale")
        assert first.read(label) == saved
        print("PASS owner login, badge write, readback and stale edit rejection")
        label, saved = check_contention(a, first, key, pin_a, label, saved)
    # Same client, same network address, different device and TLS identity.
    with serve(b) as second:
        second.rpc("device_badge_status", token=first.token, denied=True)
        second.login(key, pin_b)
        second.read(EMPTY)
        print("PASS newly connected device does not inherit the old session or label")
    with serve(a) as restarted:
        restarted.rpc("device_badge_status", token=first.token, denied=True)
        restarted.login(key, pin_a)
        assert restarted.read(label) == saved
        restarted.save(saved, EMPTY, "saved")
        assert restarted.read(EMPTY) != saved
        print("PASS restart, old session rejection, persistent label and clear")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Assertions must be enabled.")
    if Path(__file__) == SCRIPT and len(sys.argv) == 1:
        check()
    elif len(sys.argv) == 2:
        launch(Path(sys.argv[1]))
    else:
        raise SystemExit(__doc__)
