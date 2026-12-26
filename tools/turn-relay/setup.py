#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Prepares a private relay for calls from outside: one coturn configuration for
a server of your own and the matching registration for the device.

  python3 tools/turn-relay/setup.py --hostname relay.example.org --address <IPv4> \\
      --certificate fullchain.pem --key privkey.pem --ca root.pem --out .private/turn-relay

Writes turnserver.conf and remote.json, readable by you only. Both hold the same
new secret; it is never printed. Nothing is installed and nothing is contacted.
"""
import argparse
import ipaddress
import json
import os
from pathlib import Path
import re
import secrets
import ssl
import subprocess
import sys
import tempfile

HOST = re.compile(r'(?=.{1,253}\Z)(?!-)[a-z0-9-]{1,63}(?<!-)(\.(?!-)[a-z0-9-]{1,63}(?<!-))+\Z')
CERTIFICATE = re.compile(r'-----BEGIN CERTIFICATE-----.+?-----END CERTIFICATE-----', re.S)
SERVER_FILES = Path('/etc/turnserver')
# The device accepts only a peer on this same relay, so the relay may forward to
# nothing else either: a leaked login cannot reach any other address through it.
CONFIGURATION = '''# Made by RustSimHub tools/turn-relay/setup.py. Contains a secret.
listening-ip={listen}
relay-ip={listen}
{external}tls-listening-port={port}
no-udp
no-tcp
no-dtls
no-tcp-relay
no-cli
no-multicast-peers
no-tlsv1
no-tlsv1_1
cert={files}/fullchain.pem
pkey={files}/privkey.pem
fingerprint
use-auth-secret
static-auth-secret={secret}
realm={hostname}
min-port=49152
max-port=49407
total-quota=16
user-quota=4
max-bps=64000
denied-peer-ip=0.0.0.0-255.255.255.255
denied-peer-ip=::-ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff
{allowed}simple-log
'''


class Refused(Exception):
    pass


def openssl(*args, data=None):
    done = subprocess.run(['openssl', *map(str, args)], input=data, capture_output=True)
    if done.returncode:
        raise Refused('证书检查没有通过：' + args[0])
    return done.stdout


def check(hostname, certificate, key, ca):
    """The device trusts one root only, so the served chain has to end there."""
    chain = CERTIFICATE.findall(certificate.read_text())
    roots = CERTIFICATE.findall(ca.read_text())
    if not chain or len(roots) != 1:
        raise Refused('需要完整证书链，以及只含一张根证书的 CA 文件')
    with tempfile.TemporaryDirectory() as directory:
        leaf, rest, root = [Path(directory) / name for name in ('leaf', 'rest', 'root')]
        leaf.write_text(chain[0] + '\n')
        rest.write_text('\n'.join(chain[1:]) + '\n')
        root.write_text(roots[0] + '\n')
        chained = ['-untrusted', rest] if chain[1:] else []
        openssl('verify', '-no-CApath', '-no-CAstore', '-CAfile', root, *chained, '-purpose', 'sslserver',
                '-verify_hostname', hostname, leaf)
        if openssl('x509', '-in', leaf, '-noout', '-pubkey') != openssl('pkey', '-in', key, '-pubout'):
            raise Refused('私钥与证书不匹配')
    der = ssl.PEM_cert_to_DER_cert(roots[0])
    if len(der) > 8192:
        raise Refused('根证书过大')
    return der


def build(hostname, address, port, der, secret, private=None):
    if not HOST.fullmatch(hostname) or hostname.replace('.', '').isdigit():
        raise Refused('中继域名格式不对（小写域名，不能是 IP）')
    public = ipaddress.IPv4Address(address)
    if not public.is_global or public.is_multicast:
        raise Refused('中继地址必须是公网 IPv4')
    if port != 443 and not 1024 <= port < 49152:
        raise Refused('端口只能是 443 或 1024–49151')
    listen = str(ipaddress.IPv4Address(private)) if private else str(public)
    allowed = dict.fromkeys([str(public), listen])
    configuration = CONFIGURATION.format(
        listen=listen, port=port, files=SERVER_FILES, secret=secret, hostname=hostname,
        external=f'external-ip={public}/{listen}\n' if private else '',
        allowed=''.join(f'allowed-peer-ip={ip}\n' for ip in allowed))
    registration = {'protocol': 3, 'relay_handle': 'primary', 'address': f'{public}:{port}',
                    'hostname': hostname, 'ca_der': list(der), 'secret': secret}
    return configuration, json.dumps(registration, separators=(',', ':')) + '\n'


def save(out, files):
    out.mkdir(mode=0o700, parents=True)  # never over an earlier secret
    for name, text in files.items():
        fd = os.open(out / name, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, 'w') as f:
            f.write(text)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--hostname', required=True)
    parser.add_argument('--address', required=True, help='公网 IPv4')
    parser.add_argument('--private-address', help='云主机网卡上的内网 IPv4（公网地址由云平台转换时填写）')
    parser.add_argument('--port', type=int, default=5349)
    parser.add_argument('--certificate', type=Path, required=True)
    parser.add_argument('--key', type=Path, required=True)
    parser.add_argument('--ca', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args(argv)
    try:
        der = check(args.hostname, args.certificate, args.key, args.ca)
        configuration, registration = build(args.hostname, args.address, args.port, der,
                                            secrets.token_hex(32), args.private_address)
        save(args.out, {'turnserver.conf': configuration, 'remote.json': registration})
    except FileExistsError:
        sys.exit(f'{args.out} 已经存在；为了不覆盖原来的密钥，请换一个目录')
    except (Refused, OSError, ValueError) as error:
        sys.exit(str(error))
    print(f'已写入 {args.out}/turnserver.conf 和 {args.out}/remote.json（含密钥，不要提交或转发）')
    print(f'服务器：配置放到 {SERVER_FILES}，证书和私钥放到同一目录；放行 TCP {args.port}')
    print('设备：remote.json 放到媒体服务私有目录，属主 rustsimhub-media，权限 0600')


if __name__ == '__main__':
    main()
