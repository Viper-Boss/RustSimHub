#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""RustSimHub 安装与恢复检查工具 · install and recovery checks.

先验证发行签名和备份，全部通过后才列出步骤。Nothing here writes to a stick,
opens USB, runs a downloaded program or uses the network. Python 3.9+, no
packages to install; works on Windows, macOS and Linux.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import struct
import sys
import zlib

DOMAIN = b'RustSimHub.Release.v1\0'
APP_DOMAIN = b'RustSimHub.AppManifest.v1\0'
MANIFEST, SIGNATURE = 'release.json', 'release.sig'
MAX_MANIFEST = 256 * 1024
MAX_ASSET = 4 * 1024 ** 3
MAX_APP = 12 + 8192 + 64 + 24 * 1024 * 1024
BLOCK = 4 * 1024 * 1024
BOARDS = {'ufi003-v02': 'UFI003_MB_V02', 'ufi001c': 'UFI001C'}
STORAGE = (4, 8)
ROLES = ('system', 'application', 'flasher', 'document')
CHANNELS = ('preview', 'stable')
ACTIONS = ('install', 'upgrade', 'recover')
STATUS = {'verified': ('实机通过', 'verified'), 'partial': ('部分实机', 'partly verified'),
          'offline': ('仅离线测试', 'offline tests only'), 'unverified': ('未验证', 'unverified'),
          'unsupported': ('不支持', 'unsupported')}
LAYOUTS = {'ab': ('A/B 双系统', 'A/B system'), 'single': ('旧版单系统', 'older single system'),
           'stock': ('原厂系统', 'factory system')}
FORMAT_FILES = {
    1: ('rustsimhub-core', 'simhubctl', 'rustsimhub-edge', 'rustsimhub-audio-alsa',
        'Opus-COPYING.txt'),
    2: ('rustsimhub-core', 'simhubctl', 'rustsimhub-edge', 'rustsimhub-audio-alsa',
        'rustsimhub-forwarder', 'Opus-COPYING.txt'),
}
NAME = re.compile(r'[A-Za-z0-9][A-Za-z0-9_.+-]{0,127}')
HEX64 = re.compile('[0-9a-f]{64}')

# A full backup is useful only if it still holds this stick's own radio data.
NEEDED = ('aboot', 'boot', 'sbl1', 'tz', 'rpm', 'modem', 'modemst1', 'modemst2', 'fsg', 'persist')
# The only partitions a recovery may write. Everything else stays as it is on
# the stick: baseband, NV, calibration and the boot chain are never restored.
RESTORABLE = ('rootfs', 'NSHSTATE', 'system', 'cache', 'recovery', 'userdata', 'RSH_A', 'RSH_B',
              'RSH_RECORDS', 'RSH_CONFIG', 'RSH_ABUSE', 'RSH_KEYS', 'RSH_BOOTCTL', 'RSH_AUDIO',
              'RSH_APPS')

REASONS = {
    'key': ('验签公钥无效。请提供 32 字节公钥文件或 64 位十六进制公钥。',
            'The public key is not valid. Give the 32-byte key file or 64 hex digits.'),
    'missing': ('缺少文件：{}。请重新下载完整的发行文件。',
                'Missing file: {}. Download the complete release again.'),
    'file': ('{} 不是可安全读取的普通文件（链接、空文件或超过大小限制）。',
             '{} is not a regular file that can be read safely (link, empty or too large).'),
    'signature': ('{} 的签名与公钥不符。请停止安装，重新从官方发布页下载并核对公钥。',
                  'The signature of {} does not match the public key. Stop, download again from the '
                  'official release page and check the key.'),
    'manifest': ('发行清单内容无效：{}。', 'The release manifest is invalid: {}.'),
    'digest': ('{} 与签名清单不一致，文件可能损坏或被替换。请勿使用。',
               '{} differs from the signed manifest. It is damaged or was replaced. Do not use it.'),
    'unlisted': ('目录里有签名清单以外的文件：{}。请移走后重试。',
                 'The folder holds files outside the signed manifest: {}. Move them away and retry.'),
    'application': ('应用包 {} 未通过核对：{}。', 'Application package {} was refused: {}.'),
    'unsupported': ('本次发行没有适用于 {} {} GB 的{}。请勿使用其他板型的文件。',
                    'This release has no matching file for {} {} GB ({}). Do not use files for '
                    'another board.'),
    'revision': ('板号 {} 不在兼容清单里。已验证的硬件版本：{}。请核对电路板上的印字，不要仅凭芯片、外壳或基带型号判断。',
                 'Board marking {} is not on the compatibility list. Verified hardware: {}. Read '
                 'the marking on the circuit board; chip, case and baseband labels are not enough.'),
    'current': ('当前版本序号必须是正整数且不超过 64 位。', 'Expected a positive 64-bit epoch.'),
    'rollback': ('发行里的应用版本 {} 不高于当前版本 {}，设备会拒绝安装。',
                 'Application {} is not newer than the installed {}. The stick refuses it.'),
    'backup_digest': ('备份摘要与记录不一致，不能用于恢复。请重新完整备份。',
                      'The backup digest differs from the recorded one. It cannot be used for '
                      'recovery. Make a new full backup.'),
    'backup_layout': ('备份不完整或无法用于恢复：{}。', 'The backup is incomplete or unusable: {}.'),
    'backup_storage': ('备份容量为 {} 字节，不属于 {} GB 档。请核对是否选错设备。',
                       'The backup holds {} bytes, which is not a {} GB stick. Check the device.'),
    'installed': ('备份显示这根棒子已是 A/B 系统。重新初装会清空短信、通话记录和设置，请改用升级。',
                  'The backup shows an A/B system already. A fresh install erases messages, call '
                  'history and settings. Use upgrade instead.'),
    'changed': ('读取期间文件发生变化：{}。请停止其他程序后重试。',
                '{} changed while being read. Stop other programs and retry.'),
}


class Refused(Exception):
    def __init__(self, code, *details):
        self.code, self.details = code, details
        super().__init__(code)

    def text(self, lang):
        return REASONS[self.code][lang == 'en'].format(*self.details)


def need(condition, code, *details):
    if not condition:
        raise Refused(code, *details)


# Ed25519 verification, RFC 8032 section 5.1.7. Only public values pass through
# here, so constant time is not needed. Low-order and non-canonical points are
# refused, which matches verify_strict in the device updater.
P = 2 ** 255 - 19
L = 2 ** 252 + 27742317777372353535851937790883648493
D = -121665 * pow(121666, P - 2, P) % P
ROOT = pow(2, (P - 1) // 4, P)


def _add(p, q):
    a, b = (p[1] - p[0]) * (q[1] - q[0]) % P, (p[1] + p[0]) * (q[1] + q[0]) % P
    c, d = 2 * p[3] * q[3] * D % P, 2 * p[2] * q[2] % P
    e, f, g, h = b - a, d - c, d + c, b + a
    return e * f % P, g * h % P, f * g % P, e * h % P


def _mul(scalar, point):
    result = (0, 1, 1, 0)
    while scalar:
        if scalar & 1:
            result = _add(result, point)
        point = _add(point, point)
        scalar >>= 1
    return result


def _decode(raw):
    y = int.from_bytes(raw, 'little')
    sign, y = y >> 255, y & (1 << 255) - 1
    if y >= P:
        return None
    square = (y * y - 1) * pow(D * y * y + 1, P - 2, P) % P
    x = pow(square, (P + 3) // 8, P)
    if (x * x - square) % P:
        x = x * ROOT % P
    if (x * x - square) % P or (x == 0 and sign):
        return None
    if x & 1 != sign:
        x = P - x
    return x, y, 1, x * y % P


def _identity(p):
    return p[0] % P == 0 and (p[1] - p[2]) % P == 0


BASE = _decode((4 * pow(5, P - 2, P) % P).to_bytes(32, 'little'))


def ed25519_verify(public, message, signature):
    if len(public) != 32 or len(signature) != 64:
        return False
    key, r = _decode(public), _decode(signature[:32])
    s = int.from_bytes(signature[32:], 'little')
    if key is None or r is None or s >= L or _identity(_mul(8, key)) or _identity(_mul(8, r)):
        return False
    digest = hashlib.sha512(signature[:32] + public + message).digest()
    k = int.from_bytes(digest, 'little') % L
    left, right = _mul(s, BASE), _add(r, _mul(k, key))
    return ((left[0] * right[2] - right[0] * left[2]) % P == 0
            and (left[1] * right[2] - right[1] * left[2]) % P == 0)


def opened(path, limit):
    """Open one regular file, never through a link. Yields (stream, size)."""
    path = Path(path)
    try:
        before = os.lstat(path)
    except FileNotFoundError:
        raise Refused('missing', path.name) from None
    need(stat.S_ISREG(before.st_mode) and 0 < before.st_size <= limit, 'file', path.name)
    stream = open(path, 'rb')
    after = os.fstat(stream.fileno())
    if (before.st_ino, before.st_size) != (after.st_ino, after.st_size):
        stream.close()
        raise Refused('changed', path.name)
    return stream, after


def unchanged(stream, before, path):
    after = os.fstat(stream.fileno())
    need((before.st_size, before.st_mtime_ns) == (after.st_size, after.st_mtime_ns),
         'changed', Path(path).name)


def read(path, limit):
    stream, info = opened(path, limit)
    with stream:
        data = stream.read(limit + 1)
        need(len(data) == info.st_size, 'changed', Path(path).name)
        return data


def digest(path, limit):
    stream, info = opened(path, limit)
    result, size = hashlib.sha256(), 0
    with stream:
        while True:
            data = stream.read(BLOCK)
            if not data:
                break
            size += len(data)
            result.update(data)
        unchanged(stream, info, path)
    return size, result.hexdigest()


def public_key(value):
    if re.fullmatch('[0-9A-Fa-f]{64}', value):
        raw = bytes.fromhex(value)
    else:
        try:
            raw = read(value, 32)
        except Refused:
            raise Refused('key') from None
    need(len(raw) == 32 and _decode(raw) is not None, 'key')
    return raw


def strict_json(raw, code, *details):
    def pairs(items):
        need(len(dict(items)) == len(items), code, *details, 'duplicate field')
        return dict(items)
    try:
        return json.loads(raw.decode('utf-8'), object_pairs_hook=pairs)
    except (UnicodeError, ValueError, RecursionError):
        raise Refused(code, *details, 'JSON') from None


def integer(value, low, high):
    return type(value) is int and low <= value <= high


def subset(value, allowed, empty=False):
    return (type(value) is list and (empty or value) and len(set(map(str, value))) == len(value)
            and all(type(v) in (str, int) and v in allowed for v in value))


def check_manifest(value):
    """Shape of release.json. Also used by the maintainer tool before signing."""
    def good(condition, what):
        need(condition, 'manifest', what)

    good(type(value) is dict and set(value) == {'format', 'kind', 'version', 'channel',
                                                'source_commit', 'assets', 'limits', 'boards'},
         'fields')
    good(value['format'] == 1 and type(value['format']) is int
         and value['kind'] == 'rustsimhub-release', 'format')
    good(type(value['version']) is str and re.fullmatch('[0-9A-Za-z][0-9A-Za-z.+-]{0,31}',
                                                        value['version']), 'version')
    good(value['channel'] in CHANNELS, 'channel')
    good(type(value['source_commit']) is str
         and re.fullmatch('[0-9a-f]{40}', value['source_commit']), 'source_commit')
    good(type(value['assets']) is list and 0 < len(value['assets']) <= 64, 'assets')
    names = {MANIFEST, SIGNATURE}
    for asset in value['assets']:
        good(type(asset) is dict and set(asset) == {'name', 'role', 'boards', 'storage_gb',
                                                    'bytes', 'sha256'}, 'asset fields')
        name = asset['name']
        # Case-insensitive: two names must not collide on Windows or macOS.
        good(type(name) is str and NAME.fullmatch(name) and not name.endswith('.')
             and name.casefold() not in names, 'asset name')
        names.add(name.casefold())
        good(asset['role'] in ROLES, 'asset role')
        device = asset['role'] in ('system', 'application')
        good(subset(asset['boards'], BOARDS, not device), 'asset boards')
        good(subset(asset['storage_gb'], STORAGE, not device), 'asset storage')
        # One board per image: a shared entry could hide a wrong-board file.
        good(not device or len(asset['boards']) == 1, 'asset boards')
        good(integer(asset['bytes'], 1, MAX_ASSET), 'asset size')
        good(type(asset['sha256']) is str and HEX64.fullmatch(asset['sha256']), 'asset sha256')
        good(asset['role'] != 'application' or name.endswith('.rshapp'), 'asset name')
        good(asset['role'] != 'system' or name.endswith('.rshpack'), 'asset name')
    targets = [(a['role'], board, size) for a in value['assets'] if a['role'] in
               ('system', 'application') for board in a['boards'] for size in a['storage_gb']]
    good(len(set(targets)) == len(targets), 'two files for one device')
    check_limits(value['limits'])
    check_boards(value['boards'])
    tested = {(row['id'], size['gb']) for row in value['boards'] for size in row['storage']
              if size['status'] in ('verified', 'partial')}
    # No files for hardware nobody has run this on.
    good(all(target[1:] in tested for target in targets), 'untested hardware')
    good(value['channel'] == 'preview' or not any(v['blocks_stable'] for v in value['limits']),
         'stable with open limits')
    return value


def check_limits(value):
    def good(condition):
        need(condition, 'manifest', 'limits')

    good(type(value) is list and 0 < len(value) <= 64)
    for row in value:
        good(type(row) is dict and set(row) == {'id', 'boards', 'actions', 'blocks_stable',
                                                'zh', 'en'})
        good(type(row['id']) is str and re.fullmatch('[a-z0-9-]{1,40}', row['id']))
        good(subset(row['boards'], BOARDS) and subset(row['actions'], ACTIONS, True))
        good(type(row['blocks_stable']) is bool)
        good(all(type(row[k]) is str and 0 < len(row[k]) <= 500 and row[k].isprintable()
                 for k in ('zh', 'en')))
    good(len({row['id'] for row in value}) == len(value))
    return value


def check_boards(value):
    def good(condition):
        need(condition, 'manifest', 'boards')

    def rows(items, extra):
        good(type(items) is list and 0 < len(items) <= 16)
        for row in items:
            good(type(row) is dict and set(row) == {'id', 'status', 'zh', 'en', 'evidence', *extra})
            good(type(row['id']) is str and re.fullmatch('[a-z0-9-]{1,40}', row['id']))
            good(type(row['status']) is str and row['status'] in STATUS)
            good(all(type(row[k]) is str and 0 < len(row[k]) <= 500 and row[k].isprintable()
                     for k in ('zh', 'en')))
            good(type(row['evidence']) is list and all(
                type(v) is str and re.fullmatch('docs/[A-Za-z0-9/_.-]{1,120}[.]md', v)
                and '..' not in v for v in row['evidence']))
            # A claim that something works has to say where that was seen.
            good(bool(row['evidence']) or row['status'] in ('unverified', 'unsupported'))

    good(type(value) is list and [row['id'] if type(row) is dict and 'id' in row else None
                                  for row in value] == list(BOARDS))
    for board in value:
        good(set(board) == {'id', 'pcb', 'device_tree', 'storage', 'functions', 'recovery'})
        good(type(board['pcb']) is list and board['pcb'] and all(
            type(v) is str and re.fullmatch('[A-Z0-9_]{4,32}', v) for v in board['pcb']))
        good(type(board['device_tree']) is str
             and re.fullmatch('[a-z0-9,-]{3,40}', board['device_tree']))
        rows(board['storage'], ('gb',))
        good([row['gb'] for row in board['storage']] == list(STORAGE)
             and all(type(row['gb']) is int for row in board['storage']))
        for part in ('functions', 'recovery'):
            rows(board[part], ())
            good(len({row['id'] for row in board[part]}) == len(board[part]))
    return value


def check_application(path, key, boards):
    """Signed application package, same rules as rustsimhub_update::bundle."""
    name = Path(path).name

    def good(condition, what):
        need(condition, 'application', name, what)

    raw = read(path, MAX_APP)
    good(raw[:8] == b'RSHAPP01' and len(raw) >= 12, 'header')
    length = struct.unpack('>I', raw[8:12])[0]
    good(0 < length <= 8192 and len(raw) >= 76 + length, 'header')
    manifest, signature = raw[12:12 + length], raw[12 + length:76 + length]
    need(ed25519_verify(key, APP_DOMAIN + manifest, signature), 'signature', name)
    value = strict_json(manifest, 'application', name)
    good(type(value) is dict and set(value) == {
        'format', 'kind', 'board', 'arch', 'epoch', 'schema_min', 'schema_max', 'source_sha256',
        'development_fixtures', 'files'}, 'fields')
    good(type(value['format']) is int and value['format'] in FORMAT_FILES
         and value['kind'] == 'application' and value['arch'] == 'aarch64-linux'
         and value['development_fixtures'] is False, 'format')
    good([value['board']] == boards, 'board')
    good(integer(value['epoch'], 1, 2 ** 64 - 1), 'epoch')
    good(integer(value['schema_min'], 0, 2 ** 32 - 1)
         and integer(value['schema_max'], value['schema_min'], 2 ** 32 - 1), 'schema')
    good(type(value['source_sha256']) is str and HEX64.fullmatch(value['source_sha256']), 'source')
    names, offset = FORMAT_FILES[value['format']], 76 + length
    good(type(value['files']) is list and len(value['files']) == len(names), 'files')
    for entry, expected in zip(value['files'], names):
        good(type(entry) is dict and set(entry) == {'name', 'bytes', 'sha256'}
             and entry['name'] == expected and integer(entry['bytes'], 1, MAX_APP), 'files')
        data = raw[offset:offset + entry['bytes']]
        good(len(data) == entry['bytes']
             and hashlib.sha256(data).hexdigest() == entry['sha256'], expected)
        offset += entry['bytes']
    good(offset == len(raw), 'trailing data')
    return value['epoch']


def load(directory, key):
    """Signature first: nothing in the manifest is parsed before it verifies."""
    directory = Path(directory)
    raw = read(directory / MANIFEST, MAX_MANIFEST)
    signature = read(directory / SIGNATURE, 64)
    need(ed25519_verify(key, DOMAIN + raw, signature), 'signature', MANIFEST)
    return check_manifest(strict_json(raw, 'manifest'))


def check_asset(directory, asset, app_key):
    path = Path(directory) / asset['name']
    need(digest(path, MAX_ASSET) == (asset['bytes'], asset['sha256']), 'digest', asset['name'])
    if asset['role'] == 'application':
        return check_application(path, app_key, asset['boards'])
    return None


def verify(directory, key, app_key):
    release = load(directory, key)
    listed = {MANIFEST, SIGNATURE} | {a['name'] for a in release['assets']}
    extra = sorted(set(os.listdir(directory)) - listed)
    need(not extra, 'unlisted', ', '.join(ascii(name)[1:-1] for name in extra[:5]))
    return release, {a['name']: check_asset(directory, a, app_key) for a in release['assets']}


def pick(release, role, board, storage, label):
    for asset in release['assets']:
        if asset['role'] == role and board in asset['boards'] and storage in asset['storage_gb']:
            return asset
    raise Refused('unsupported', BOARDS[board], storage, label)


def hardware(release, board, pcb):
    row = next(row for row in release['boards'] if row['id'] == board)
    marking = re.sub('[^A-Z0-9]+', '_', pcb.upper()).strip('_')
    need(marking in row['pcb'], 'revision', marking or '?', ', '.join(row['pcb']))
    return row


def gpt(header, entries_at, lba, sectors):
    """One GPT copy: checked header fields and its raw entry bytes."""
    def good(condition, what):
        need(condition, 'backup_layout', what)

    good(header[:8] == b'EFI PART', 'GPT')
    revision, size, checksum, reserved = struct.unpack_from('<4I', header, 8)
    good(revision == 0x10000 and size == 92 and reserved == 0, 'GPT header')
    good(zlib.crc32(header[:16] + bytes(4) + header[20:92]) == checksum, 'GPT header CRC')
    current, peer, first, last = struct.unpack_from('<4Q', header, 24)
    good(current == lba and peer == sectors - lba
         and 34 <= first <= last < sectors - 33, 'GPT range')
    at, count, width, crc = struct.unpack_from('<Q3I', header, 72)
    good(0 < count <= 128 and width == 128 and at == (2 if lba == 1 else sectors - 33),
         'GPT entries')
    entries = entries_at(at * 512, count * width)
    good(len(entries) == count * width and zlib.crc32(entries) == crc, 'GPT entry CRC')
    return first, last, header[56:72], entries


def partitions(stream, size):
    def at(offset, length):
        stream.seek(offset)
        return stream.read(length)

    need(size % 512 == 0 and size >= 128 * 512, 'backup_layout', 'size')
    sectors = size // 512
    main = gpt(at(512, 512), at, 1, sectors)
    spare = gpt(at(size - 512, 512), at, sectors - 1, sectors)
    need(main == spare, 'backup_layout', 'GPT copies differ')
    first, last, _, entries = main
    result, used = {}, []
    for offset in range(0, len(entries), 128):
        row = entries[offset:offset + 128]
        if row[:16] == bytes(16):
            continue
        start, end = struct.unpack_from('<2Q', row, 32)
        try:
            name = row[56:].decode('utf-16-le').split('\0', 1)[0]
        except UnicodeError:
            name = ''
        need(NAME.fullmatch(name) and name not in result and first <= start <= end <= last
             and all(end < a or start > b for a, b in used), 'backup_layout', 'partition table')
        used.append((start, end))
        result[name] = {'first_sector': start, 'sectors': end - start + 1}
    lost = [name for name in NEEDED if name not in result]
    need(not lost, 'backup_layout', 'no ' + ', '.join(lost))
    return result


def fits(size, storage):
    # Same bounds as tools/system/storage_layout.py capacity_profile().
    return storage * 875_000_000 <= size <= storage * 1024 ** 3


def check_backup(path, expected, storage=None):
    """Read a whole-disk backup end to end and list what a recovery may restore."""
    need(bool(HEX64.fullmatch(expected)), 'backup_digest')
    stream, info = opened(path, 16 * 1024 ** 3)
    with stream:
        size = info.st_size
        if storage is not None:
            need(fits(size, storage), 'backup_storage', size, storage)
        table = partitions(stream, size)
        restore = {name: row for name, row in table.items() if name in RESTORABLE}
        need(any(name in restore for name in ('rootfs', 'system', 'RSH_A')), 'backup_layout',
             'no system partition')
        hashes = {name: hashlib.sha256() for name in restore}
        whole, offset = hashlib.sha256(), 0
        stream.seek(0)
        while True:
            data = stream.read(BLOCK)
            if not data:
                break
            whole.update(data)
            for name, row in restore.items():
                low = max(row['first_sector'] * 512 - offset, 0)
                high = min((row['first_sector'] + row['sectors']) * 512 - offset, len(data))
                if low < high:
                    hashes[name].update(data[low:high])
            offset += len(data)
        unchanged(stream, info, path)
    need(offset == size and whole.hexdigest() == expected, 'backup_digest')
    return {
        'bytes': size, 'sha256': expected, 'layout': (
            'ab' if 'RSH_A' in table else 'single' if 'rootfs' in table else 'stock'),
        'restorable': [{'name': name, **restore[name], 'sha256': hashes[name].hexdigest()}
                       for name in sorted(restore, key=lambda n: restore[n]['first_sector'])],
        'keep': sorted(set(table) - set(restore)),
    }


def steps(action, asset, flasher, epoch, layout=None):
    """Bilingual steps. Only entries that exist in this repository are named."""
    if action == 'install':
        tool = flasher['name'] if flasher else 'RustFlashKit'
        return [
            ('再次确认板号印字与所选板型一致。初装会重建系统分区，原系统里的数据不会保留。',
             'Check the printed board number again. Installing rebuilds the system partitions and '
             'does not keep data from the old system.'),
            ('把整机备份另存一份到其他磁盘。刷写期间保持 USB 和电脑供电。',
             'Copy the full backup to another disk. Keep USB and computer power stable.'),
            (f'打开 {tool}，导入 {asset["name"]}。工具会再次核对整机包的签名和分区目标，提示不符就停止。',
             f'Open {tool} and import {asset["name"]}. It checks the package signature and target '
             'partitions again. Stop if it reports a mismatch.'),
            ('等待写入和回读都完成，再拔插一次 USB。中途失败时保留现场，不要反复重试。',
             'Wait until writing and read-back both finish, then replug USB once. After a failure '
             'keep the state as it is and do not keep retrying.'),
            ('用 USB 打开 https://10.55.0.2:8443，核对证书后用本机设置码创建管理员，再到“网络”配置 Wi-Fi。',
             'Open https://10.55.0.2:8443 over USB, check the certificate, create the owner with '
             'the setup code, then set up Wi-Fi under Network.'),
        ]
    if action == 'upgrade':
        return [
            ('确认没有正在进行的通话。需要留底时，由设备本地 Root 停止 Core，再用 rustsimhub-recovery export-device 导出加密备份。',
             'Make sure no call is active. To keep a copy of the data, local root stops Core '
             'and exports an encrypted backup with rustsimhub-recovery export-device.'),
            (f'以所有者登录，打开“系统设置 → 固件更新”，选择 {asset["name"]}，核对版本为 {epoch}。',
             f'Sign in as owner, open Settings → Firmware update, choose {asset["name"]} and check '
             f'that the version is {epoch}.'),
            ('点击安装后等待页面给出结果。设备会自行核对签名和健康状态，未通过时自动恢复原版本。',
             'Install and wait for the result. The stick checks the signature and its own health '
             'and restores the previous version if the check fails.'),
            ('结果不明时先刷新状态，不要重复安装。多根棒子逐台升级，确认一台再做下一台。',
             'If the result is unknown, refresh the status instead of installing again. Upgrade '
             'several sticks one at a time.'),
        ]
    if layout == 'stock':
        return [
            ('这份备份是原厂系统。安装 RustSimHub 会改变分区表，之后不能把它直接写回，目前没有恢复原厂系统的步骤。',
             'This backup holds the factory system. Installing RustSimHub changes the partition '
             'table, so it cannot simply be written back. There are no steps back to factory '
             'firmware yet.'),
            ('请妥善保存它，其中有这根棒子自己的基带、NV 和校准数据，丢失后无法重做。',
             'Keep it safe. It holds this stick\'s own baseband, NV and calibration data, which '
             'cannot be recreated.'),
            ('要恢复已装好的 RustSimHub，请改用安装之后做的整机备份。',
             'To recover an installed RustSimHub, use a full backup made after installation.'),
        ]
    slot = [('A/B 系统仍能启动：由设备本地 Root 运行 rustsimhub-firmware-slot rollback，下次启动改用备用系统。',
             'A/B system still boots: local root runs rustsimhub-firmware-slot rollback on the '
             'stick, and the next boot uses the other slot.')]
    return [
        ('应用升级失败：等待设备自动恢复原版本，再刷新“固件更新”核对。无需刷机。',
         'Failed application update: wait for the automatic return to the previous version, then '
         'refresh Firmware update. No flashing is needed.'),
        *(slot if layout == 'ab' else []),
        ('无法启动：先用 RustFlashKit 只读核对型号，并确认当前分区表与备份一致，不一致就停止。',
         'Does not boot: read the model with RustFlashKit first and confirm that the current '
         'partition table equals the backup. Stop if it does not.'),
        ('恢复只写下方列出的系统分区，作为一组全部写完，写后逐个回读核对摘要。只恢复其中一个会使系统与数据不匹配。',
         'Restore only the system partitions listed below, all of them as one set, and read each '
         'one back against its digest. Restoring just one leaves system and data mismatched.'),
        ('基带、NV、校准和引导链分区一律不写。只能使用同一根棒子的备份，其他棒子的备份会损坏它。',
         'Never write baseband, NV, calibration or boot-chain partitions. Use only the backup of '
         'this same stick; another stick\'s backup damages it.'),
        ('恢复后短信、通话记录和设置回到备份时的状态。先核对转发记录和未知操作，不要直接补发或重拨。',
         'Messages, call history and settings return to the time of the backup. Check forwarding '
         'records and unknown operations first; do not resend or redial.'),
        ('整机备份恢复尚未在真机上完整验证，动手前先确认能再次进入 9008 模式。',
         'A full restore has not been fully verified on a real stick. Make sure 9008 mode can be '
         'entered again before starting.'),
    ]


def show(report, lang, stream):
    both = [0, 1] if lang == 'both' else [int(lang == 'en')]

    def line(zh, en):
        for index in both:
            print((zh, en)[index], file=stream)

    if report.get('action') == 'verify-app':
        line(f'固件包验签通过，板型 {report["board"]}，版本序号 {report["epoch"]}。',
             f'Package verified for {report["board"]}, epoch {report["epoch"]}.')
        line(f'公钥 SHA-256：{report["key_sha256"]}', f'Public key SHA-256: {report["key_sha256"]}')
        line('安装前仍须在设备上核对版本、数据库范围和可用空间。',
             'The device must still check the version, database range and free space.')
    if report.get('release'):
        r = report['release']
        line(f'发行 {r["version"]}（{"预览版" if r["channel"] == "preview" else "正式版"}）签名有效，'
             f'源码 {r["source_commit"]}',
             f'Release {r["version"]} ({r["channel"]}): signature valid, source '
             f'{r["source_commit"]}')
        line(f'验签公钥 SHA-256：{report["key_sha256"]}', f'Key SHA-256: {report["key_sha256"]}')
        for name in report['checked']:
            line(f'  已核对 {name}', f'  checked {name}')
    if report.get('backup'):
        b = report['backup']
        line(f'备份可读，摘要一致，共 {b["bytes"]} 字节。',
             f'Backup readable, digest matches, {b["bytes"]} bytes.')
        name = LAYOUTS[b['layout']]
        line(f'备份内的系统：{name[0]}', f'System in the backup: {name[1]}')
    if report.get('steps'):
        line('\n步骤：', '\nSteps:')
        for number, pair in enumerate(report['steps'], 1):
            line(f'{number}. {pair[0]}', f'{number}. {pair[1]}')
    if report.get('backup') and report['backup']['layout'] != 'stock' and \
            report['action'] in ('backup', 'recover'):
        line('\n可恢复的系统分区（起始扇区、扇区数、SHA-256）：',
             '\nRestorable system partitions (first sector, sectors, SHA-256):')
        for row in report['backup']['restorable']:
            print(f'  {row["name"]:<12} {row["first_sector"]:>9} {row["sectors"]:>9}  '
                  f'{row["sha256"]}', file=stream)
    if report.get('backup') and report['action'] in ('backup', 'recover'):
        keep = ', '.join(report['backup']['keep'])
        line('不得写入：' + keep, 'Never write: ' + keep)
    for board in report.get('boards', ()):
        line(f'\n{BOARDS[board["id"]]}，硬件版本 {", ".join(board["pcb"])}：',
             f'\n{BOARDS[board["id"]]}, hardware {", ".join(board["pcb"])}:')
        for part, title in (('storage', ('安装', 'install')), ('functions', None),
                            ('recovery', ('恢复', 'recovery'))):
            for row in board[part]:
                zh, en = title or ('功能', 'function')
                size = f' {row["gb"]} GB' if part == 'storage' else ''
                line(f'- [{zh}{size}] {STATUS[row["status"]][0]}：{row["zh"]}',
                     f'- [{en}{size}] {STATUS[row["status"]][1]}: {row["en"]}')
    if report.get('limits'):
        line('\n已知限制：', '\nKnown limitations:')
        for row in report['limits']:
            line('- ' + row['zh'], '- ' + row['en'])
    line('\n本工具只做检查，没有写入设备。', '\nThis tool only checks. Nothing was written to a device.')


def run(args):
    if getattr(args, 'current', None) is not None:
        need(integer(args.current, 1, 2 ** 64 - 1), 'current')
    report = {'action': args.action, 'passed': True, 'device_written': False}
    if args.action == 'verify-app':
        key = public_key(args.key)
        epoch = check_application(args.package, key, [args.board])
        if args.current is not None:
            need(epoch > args.current, 'rollback', epoch, args.current)
        report.update(board=args.board, epoch=epoch, key_sha256=hashlib.sha256(key).hexdigest())
        return report
    if args.action in ('verify', 'boards', 'install', 'upgrade'):
        key = public_key(args.key)
        app_key = public_key(args.app_key) if args.app_key else key
        report['key_sha256'] = hashlib.sha256(key).hexdigest()
        if args.action == 'verify':
            release, epochs = verify(args.directory, key, app_key)
            report['checked'] = sorted(epochs)
            limits = release['limits']
        elif args.action == 'boards':
            release = load(args.directory, key)
            report['checked'], report['boards'], limits = [], release['boards'], []
        else:
            release = load(args.directory, key)
            board = next(row for row in release['boards'] if row['id'] == args.board)
            if args.action == 'install':
                hardware(release, args.board, args.pcb)
            role, label = (('system', '整机包 / system package') if args.action == 'install'
                           else ('application', '应用包 / application'))
            asset = pick(release, role, args.board, args.storage, label)
            flasher = next((a for a in release['assets'] if a['role'] == 'flasher'), None)
            wanted = [asset] + ([flasher] if flasher and args.action == 'install' else [])
            epoch = [check_asset(args.directory, a, app_key) for a in wanted][0]
            if args.action == 'upgrade':
                need(epoch > args.current, 'rollback', epoch, args.current)
                report['epoch'] = epoch
            else:
                report['backup'] = check_backup(args.backup, args.backup_sha256, args.storage)
                need(report['backup']['layout'] != 'ab', 'installed')
            report['checked'] = [a['name'] for a in wanted]
            report['steps'] = steps(args.action, asset, flasher, epoch)
            # The person is about to change this stick: show what can go wrong
            # and which ways back exist, not the whole list of functions.
            report['boards'] = [{**board, 'functions': [], 'storage': [
                row for row in board['storage'] if row['gb'] == args.storage]}]
            limits = [row for row in release['limits'] if args.board in row['boards']
                      and (not row['actions'] or args.action in row['actions'])]
        report['release'] = {k: release[k] for k in ('version', 'channel', 'source_commit')}
        report['limits'] = limits
    else:
        report['backup'] = check_backup(args.image, args.sha256, args.storage)
        if args.action == 'recover':
            report['steps'] = steps('recover', None, None, None,
                                    report['backup']['layout'])
    return report


def parser():
    result = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument('--lang', choices=('both', 'zh', 'en'), default='both')
    common.add_argument('--json', action='store_true', help='机器可读输出 · machine-readable')
    signed = argparse.ArgumentParser(add_help=False)
    signed.add_argument('directory', type=Path, help='下载文件所在目录 · folder with the downloads')
    signed.add_argument('--key', required=True,
                        help='从可信渠道取得的发行公钥 · release public key from a trusted channel')
    signed.add_argument('--app-key', help='应用包使用另一把公钥时提供 · only if applications use '
                                          'another key')
    device = argparse.ArgumentParser(add_help=False)
    device.add_argument('--board', choices=tuple(BOARDS), required=True)
    device.add_argument('--storage', type=int, choices=STORAGE, required=True, help='GB')
    image = argparse.ArgumentParser(add_help=False)
    image.add_argument('image', type=Path, help='整机备份 · whole-disk backup')
    image.add_argument('--sha256', required=True, help='备份时记录的摘要 · digest noted at backup')
    image.add_argument('--storage', type=int, choices=STORAGE, help='GB')
    sub = result.add_subparsers(dest='action', required=True)
    standalone = sub.add_parser('verify-app', parents=[common],
                                help='验签单个固件包 · verify one signed .rshapp')
    standalone.add_argument('package', type=Path)
    standalone.add_argument('--key', required=True, help='可信公钥文件或十六进制 · trusted key file or hex')
    standalone.add_argument('--board', choices=tuple(BOARDS), required=True)
    standalone.add_argument('--current', type=int, help='可选，已安装的版本序号 · installed epoch')
    sub.add_parser('verify', parents=[common, signed], help='核对全部发行文件 · check a release')
    sub.add_parser('backup', parents=[common, image], help='核对整机备份 · check a backup')
    sub.add_parser('boards', parents=[common, signed],
                   help='兼容与恢复清单 · compatibility and recovery list')
    install = sub.add_parser('install', parents=[common, signed, device],
                             help='初装前检查和步骤 · before a first install')
    install.add_argument('--pcb', required=True, help='电路板上印的完整板号 · full marking printed '
                                                      'on the circuit board, e.g. UFI001C_MB_V01')
    install.add_argument('--backup', type=Path, required=True)
    install.add_argument('--backup-sha256', required=True)
    upgrade = sub.add_parser('upgrade', parents=[common, signed, device],
                             help='升级前检查和步骤 · before an upgrade')
    upgrade.add_argument('--current', type=int, required=True,
                         help='当前固件版本号 · installed version')
    sub.add_parser('recover', parents=[common, image], help='恢复步骤 · recovery steps')
    return result


def main(argv=None):
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, 'reconfigure'):
            stream.reconfigure(errors='replace')
    args = parser().parse_args(argv)
    try:
        report = run(args)
    except Refused as error:
        if args.json:
            print(json.dumps({'action': args.action, 'passed': False, 'device_written': False,
                              'reason': error.code}))
        else:
            for lang in (('zh', 'en') if args.lang == 'both' else (args.lang,)):
                print(error.text(lang), file=sys.stderr)
        return 2
    except OSError as error:
        print(f'读取失败 · read failed: {error.strerror}', file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        show(report, args.lang, sys.stdout)
    return 0


if __name__ == '__main__':
    sys.exit(main())
