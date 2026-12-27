# SPDX-License-Identifier: AGPL-3.0-only
"""Only called by the ignored Rust test, inside a disposable user + network namespace."""
import contextlib
import ipaddress
import json
import os
import socket
import subprocess
import sys
import time


def ip(*args):
    subprocess.run(["ip", *args], check=True)


@contextlib.contextmanager
def daemon(args):
    # In a one-UID user namespace the service cannot drop to UID 65534.
    cfg = [arg for arg in args if not arg.startswith(("--user=", "--group=", "--keep-in-foreground"))]
    cmd = [os.getenv("DNSMASQ", "/usr/sbin/dnsmasq"), *cfg, "--no-daemon"]
    with subprocess.Popen(cmd, stderr=subprocess.PIPE, text=True) as proc:
        try:
            time.sleep(0.14)
            if proc.poll() is not None:
                raise RuntimeError(proc.stderr.read())
            yield
        except Exception:
            proc.terminate()
            print(proc.communicate(timeout=2)[1],file=sys.stderr)
            raise
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                proc.kill()


def decode(data, size):
    assert len(data) % size == 0
    return [str(ipaddress.ip_address(data[i:i+size])) for i in range(0, len(data), size)]


def dhcp_offer(client):
    token = os.urandom(4)
    interface = json.loads(subprocess.check_output(["ip", "-j", "link", "show", "dev", "client0"]))
    hw = bytes.fromhex(interface[0]["address"].replace(":", ""))
    message = b"\x01\x01\x06\x00" + token + b"\x00\x00\x80\x00" + bytes(16) + hw
    message = message.ljust(236, b"\0") + bytes([99, 130, 83, 99, 53, 1, 1, 55, 3, 1, 3, 6, 255])
    for _ in range(4):
        client.sendto(message.ljust(300, b"\0"), ("255.255.255.255", 67))
        try:
            reply, peer = client.recvfrom(2048)
        except TimeoutError:
            continue
        if peer != ("10.55.0.2", 67) or reply[4:8] != token or reply[0] != 2:
            continue
        assert decode(reply[16:20], 4) == ["10.55.0.1"]
        at = 240
        options = {}
        while at < len(reply) and reply[at] != 255:
            if reply[at] == 0:
                at += 1
                continue
            number, length = reply[at:at+2]
            assert number not in options
            options[number] = reply[at+2:at+2+length]
            at += length + 2
        assert options[53] == b"\x02"
        return decode(options.get(3, b""), 4), decode(options.get(6, b""), 4)
    raise AssertionError("No DHCP offer in the private network")


def receive_ra(client):
    index = socket.if_nametoindex("client0")
    until = time.monotonic() + 8
    while time.monotonic() < until:
        client.sendto(bytes([133]) + bytes(7), ("ff02::2", 0, 0, index))
        try:
            packet, peer = client.recvfrom(4096)
        except TimeoutError:
            continue
        if packet[0] != 134 or peer[3] != index:
            continue
        assert int.from_bytes(packet[6:8], "big") > 0
        offset, prefix, resolvers = 16, False, []
        while offset < len(packet):
            kind, units = packet[offset:offset+2]
            assert units and offset + units * 8 <= len(packet)
            block = packet[offset:offset + units * 8]
            if kind == 3:
                prefix |= block[2] == 64 and decode(block[16:], 16) == ["fd55:0:1::"]
            if kind == 25:
                resolvers.extend(decode(block[8:], 16))
            offset += units * 8
        assert prefix, "missing USB prefix"
        return resolvers
    raise AssertionError("No router advertisement in the private network")


def check(config, expected4, expected6):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
        client.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, b"client0\0")
        client.setsockopt(socket.SOL_SOCKET, socket.SO_BROADCAST, 1)
        # DISCOVER sets the BOOTP broadcast flag. Listen for broadcasts
        # on the private client veth and check the offering peer as well.
        client.bind(("255.255.255.255", 68))
        client.settimeout(1)
        with daemon(config["dhcp"]):
            gateway, servers = dhcp_offer(client)
            assert gateway == (["10.55.0.2"] if expected4 else []), gateway
            assert servers == expected4, servers
    if config["ra"] is None:
        assert expected6 is None
        return
    with socket.socket(socket.AF_INET6, socket.SOCK_RAW, socket.IPPROTO_ICMPV6) as client:
        client.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, b"client0\0")
        client.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_MULTICAST_HOPS, 255)
        client.settimeout(1)
        with daemon(config["ra"]):
            servers = receive_ra(client)
            assert servers == expected6, servers


def main():
    if (len(sys.argv) != 3 or os.readlink("/proc/self/ns/net") == sys.argv[2]
            or {name for _, name in socket.if_nameindex()} != {"lo"}):
        raise SystemExit("Requires the Rust test's empty network namespace")
    configs = json.loads(sys.argv[1])
    ip("link", "set", "lo", "up")
    ip("link", "add", "usb0", "type", "veth", "peer", "name", "client0")
    ip("link", "set", "usb0", "up")
    ip("link", "set", "client0", "up")
    ip("addr", "add", "10.55.0.2/29", "dev", "usb0")
    for interface in ("all","usb0","client0"):
        for setting,value in [("rp_filter","0"),("accept_local","1")]:
            with open(f"/proc/sys/net/ipv4/conf/{interface}/{setting}", "w") as f:
                f.write(value)
    ip("-6", "addr", "add", "fd55:0:1::1/64", "dev", "usb0", "nodad")
    time.sleep(2)
    cases = [
        (["192.168.50.1", "10.0.0.10"], ["2001:db8::1", "2001:db8::2"]),
        (["192.168.50.1"], []),
        (["9.9.9.9", "149.112.112.112"], ["2620:fe::fe", "2620:fe::9"]),
        ([], None),
    ]
    for i, (config, (v4, v6)) in enumerate(zip(configs, cases, strict=True), 1):
        check(config, v4, v6)
        print(f"USB DNS scenario {i} passed", flush=True)


if __name__ == "__main__":
    main()
