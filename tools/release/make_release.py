#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Maintainer side: build, sign and self-check a release folder; render the list pages.

Runs offline. It never uploads, tags or publishes, and never copies the seed.
"""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path[:0] = [str(HERE), str(ROOT / 'tools/release-audit')]
import public  # noqa: E402
import rustsimhub_release as release  # noqa: E402

LIMITS, BOARDS = HERE / 'limits.json', HERE / 'boards.json'
PKCS8 = bytes.fromhex('302e020100300506032b657004220420')
SPKI = bytes.fromhex('302a300506032b6570032100')


def limits():
    return release.check_limits(release.strict_json(LIMITS.read_bytes(), 'manifest'))


def boards():
    return release.check_boards(release.strict_json(BOARDS.read_bytes(), 'manifest'))


def asset(directory, spec):
    """name:role[:board[:GB,GB]]"""
    name, role, board, storage = (spec.split(':') + ['', '', ''])[:4]
    path = Path(directory) / name
    size, digest = release.digest(path, release.MAX_ASSET)
    # Archives stay opaque to this scan; file names and loose documents do not.
    public.inspect(name, release.read(path, size) if role == 'document' and size <= 16 << 20
                   else b'')
    return {'name': name, 'role': role, 'boards': [board] if board else [],
            'storage_gb': [int(v) for v in storage.split(',')] if storage else [],
            'bytes': size, 'sha256': digest}


def openssl(*arguments, **options):
    done = subprocess.run(['openssl', *arguments], capture_output=True, timeout=30, check=False,
                          **options)
    if done.returncode:
        raise ValueError('openssl refused ' + arguments[0])
    return done.stdout


def signer(seed_path):
    """The seed reaches OpenSSL through a pipe and is never written elsewhere."""
    info = os.lstat(seed_path)
    if info.st_mode & 0o077:
        raise ValueError('seed must be readable by its owner only')
    der = PKCS8 + release.read(seed_path, 32)
    if len(der) != 48:
        raise ValueError('seed must be 32 bytes')
    key = openssl('pkey', '-inform', 'DER', '-in', '/dev/stdin', '-pubout', '-outform', 'DER',
                  input=der)
    if not key.startswith(SPKI) or len(key) != 44:
        raise ValueError('unexpected public key')

    def sign(message):
        with tempfile.NamedTemporaryFile() as file:
            file.write(message)
            file.flush()
            return openssl('pkeyutl', '-sign', '-keyform', 'DER', '-inkey', '/dev/stdin', '-rawin',
                           '-in', file.name, input=der)
    return key[12:], sign


def write_new(path, data):
    with open(path, 'xb') as file:
        file.write(data)
        file.flush()
        os.fsync(file.fileno())


def make(directory, version, channel, source, specs, seed, app_key=None):
    directory = Path(directory)
    value = release.check_manifest({
        'format': 1, 'kind': 'rustsimhub-release', 'version': version, 'channel': channel,
        'source_commit': source, 'assets': [asset(directory, spec) for spec in specs],
        'limits': limits(), 'boards': boards()})
    raw = json.dumps(value, ensure_ascii=False, indent=1).encode() + b'\n'
    key, sign = signer(seed)
    signature = sign(release.DOMAIN + raw)
    targets = [directory / release.MANIFEST, directory / release.SIGNATURE]
    if any(path.exists() or path.is_symlink() for path in targets):
        raise ValueError('release.json or release.sig already exists')
    made = []
    try:
        for path, data in zip(targets, (raw, signature)):
            write_new(path, data)
            made.append(path)
        # The same check a user runs. A folder that fails it is not left signed.
        release.verify(directory, key, app_key or key)
    except BaseException:
        for path in made:
            path.unlink()
        raise
    return key


def limits_page():
    names = release.BOARDS
    actions = {'install': ('初装', 'install'), 'upgrade': ('升级', 'upgrade'),
               'recover': ('恢复', 'recover')}
    out = ['# 已知限制 · Known limitations', '',
           '本页由 `tools/release/limits.json` 生成，同样的内容会写进签名的发行清单。',
           '标 ● 的条目解决前只能发布预览版。　[中文](#中文)　·　[English](#english)', '',
           'Generated from `tools/release/limits.json`; the same text goes into every signed '
           'release manifest. Only preview releases are possible while any ● item is open.', '']
    for title, lang, head in (('中文', 'zh', '| | 限制 | 板型 | 涉及操作 |'),
                              ('English', 'en', '| | Limitation | Boards | Applies to |')):
        out += ['## ' + title, '', head, '| :---: | --- | --- | --- |']
        for row in limits():
            applies = [actions[a][lang == 'en'] for a in row['actions']] or [('全部', 'all')[
                lang == 'en']]
            out.append(f'| {"●" if row["blocks_stable"] else ""} | {row[lang]} | '
                       f'{", ".join(names[b] for b in row["boards"])} | {", ".join(applies)} |')
        out.append('')
    return '\n'.join(out)


TITLES = {
    'upgrade': ('应用升级', 'Application upgrade'), 'wifi': ('Wi-Fi', 'Wi-Fi'),
    'messages': ('短信与转发', 'Messages and forwarding'), 'calls': ('电话', 'Calls'),
    'bluetooth': ('蓝牙', 'Bluetooth'), 'hotspot': ('手机热点配网', 'Phone hotspot setup'),
    'application': ('应用升级失败', 'Failed application upgrade'),
    'slot': ('切换 A/B 系统', 'Switch A/B system'), 'data': ('找回业务数据', 'Bring back data'),
    'system': ('整机备份恢复', 'Restore from full backup'),
    'boot': ('引导链回退', 'Undo boot-chain migration'),
    'factory': ('回到原厂系统', 'Return to factory firmware')}

COMPAT = {'zh': """## 中文

### 先确认硬件版本

1. 看电路板上印的完整板号，例如 `UFI001C_MB_V01`。末尾的 `V01` 也是硬件版本的一部分。
2. 芯片型号、外壳和基带标签都不能代替板号。不同板型出现过相同的基带标签。
3. 只有下表列出的板号有实机证据。其他板号，包括同系列的其他版本，请勿安装。
4. 同样标称 4 GB 的棒子，实际容量和分区排布也可能不同。以本机分区表为准，不要套用另一根的分区或备份。

二手棒子的存储可能已经老化。备份读两次结果不同，或写入后回读不一致，就不要继续使用。

### 安装支持

| 板号 | 容量 | 状态 | 说明 |
| --- | ---: | --- | --- |""", 'en': """## English

### Identify the hardware first

1. Read the full marking printed on the circuit board, for example `UFI001C_MB_V01`. The trailing `V01` is the hardware revision.
2. The chip, the case and the baseband label do not replace it. Different boards have carried the same baseband label.
3. Only the markings below have device evidence. Do not install on any other marking, including other revisions of the same series.
4. Two sticks sold as 4 GB can differ in real capacity and partition layout. Go by the stick's own partition table and never reuse another stick's layout or backup.

Storage in second-hand sticks may be worn. Stop if two backup reads differ or a read-back does not match what was written.

### Installation

| Marking | Storage | Status | Notes |
| --- | ---: | --- | --- |"""}


def cell(row, lang):
    text = row[lang]
    links = ' '.join(f'[{n}]({"../" + p.removeprefix("docs/")})'
                     for n, p in enumerate(row['evidence'], 1))
    return text + (('　证据 ' if lang == 'zh' else ' Evidence ') + links if links else '')


def compatibility_page():
    out = ['# 兼容性与恢复方式 · Compatibility and recovery', '',
           '本页由 `tools/release/boards.json` 生成，同样的内容会写进签名的发行清单。'
           '　[中文](#中文)　·　[English](#english)', '',
           'Generated from `tools/release/boards.json`; the same text goes into every signed '
           'release manifest.', '']
    for lang in ('zh', 'en'):
        en = lang == 'en'

        def state(row):
            return release.STATUS[row['status']][en]
        out.append(COMPAT[lang])
        for board in boards():
            for row in board['storage']:
                out.append(f'| {", ".join(board["pcb"])} | {row["gb"]} GB | {state(row)} | '
                           f'{cell(row, lang)} |')
        for part, title, head in (
                ('functions', ('功能', 'Functions'), ('| 功能 | 状态 | 说明 |',
                                                    '| Function | Status | Notes |')),
                ('recovery', ('恢复方式', 'Recovery'), ('| 方式 | 状态 | 说明 |',
                                                    '| Method | Status | Notes |'))):
            for board in boards():
                out += ['', f'### {release.BOARDS[board["id"]]} · {title[en]}', '', head[en],
                        '| --- | --- | --- |']
                out += [f'| {TITLES[row["id"]][en]} | {state(row)} | {cell(row, lang)} |'
                        for row in board[part]]
        out += ['', ('状态说明：“实机通过”只覆盖证据中的设备和场景。“部分实机”表示只核对过部分设备或步骤。'
                     '操作步骤见[安装、升级与恢复](install-and-recover.md)，其他限制见[已知限制](known-limitations.md)。',
                     '“Verified” covers only the devices and cases in the evidence. “Partly '
                     'verified” means that only some devices or steps were checked. Most evidence '
                     'is in Chinese. See [Install, upgrade and recover]'
                     '(install-and-recover.en.md) for the steps and [Known limitations]'
                     '(known-limitations.md) for the rest.')[en], '']
    return '\n'.join(out)


PAGES = {ROOT / 'docs/release/known-limitations.md': limits_page,
         ROOT / 'docs/release/compatibility.md': compatibility_page}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    sign = sub.add_parser('sign')
    sign.add_argument('directory', type=Path)
    sign.add_argument('--version', required=True)
    sign.add_argument('--channel', choices=release.CHANNELS, required=True)
    sign.add_argument('--source-commit', required=True)
    sign.add_argument('--asset', action='append', required=True,
                      help='NAME:ROLE[:BOARD:GB[,GB]], roles ' + ', '.join(release.ROLES))
    sign.add_argument('--seed', type=Path, required=True, help='private 32-byte release seed')
    sign.add_argument('--app-key', help='application public key, if it differs')
    docs = sub.add_parser('pages')
    docs.add_argument('--check', action='store_true')
    args = parser.parse_args()
    if args.command == 'pages':
        for path, content in PAGES.items():
            if not args.check:
                path.write_text(content(), encoding='utf-8')
            elif path.read_text(encoding='utf-8') != content():
                sys.exit(path.name + ' is out of date; run make_release.py pages')
        return
    try:
        key = make(args.directory, args.version, args.channel, args.source_commit, args.asset,
                   args.seed, release.public_key(args.app_key) if args.app_key else None)
    except release.Refused as error:
        sys.exit(error.text('en'))
    except (ValueError, OSError, subprocess.TimeoutExpired) as error:
        sys.exit('refused: ' + (re.sub(r'\s+', ' ', str(error)) or type(error).__name__))
    print(json.dumps({'signed': True, 'self_check': True, 'published': False,
                      'public_key': key.hex()}))


if __name__ == '__main__':
    main()
