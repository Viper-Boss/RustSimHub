# SPDX-License-Identifier: AGPL-3.0-only
"""Plan changes to the signed application store on an existing A/B GPT.

Input and output are sfdisk dump files. This tool does not open block devices.
"""

import argparse
from pathlib import Path
import re
import uuid


SECTORS_PER_MIB = 2048
APP_SECTORS = 256 * SECTORS_PER_MIB
LINUX_FILESYSTEM = '0FC63DAF-8483-4772-8E79-3D69D8477DE4'
STORAGE_LABELS = (
    'RSH_A', 'RSH_B', 'RSH_RECORDS', 'RSH_CONFIG', 'RSH_ABUSE', 'RSH_KEYS',
    'RSH_BOOTCTL', 'RSH_AUDIO',
)
EXPANDED_4GB = dict(zip(
    STORAGE_LABELS[:-1] + ('RSH_APPS',),
    (1024, 1024, 256, 128, 64, 64, 8, 832),
))
ENTRY = re.compile(r'([^\s]+)\s+: start=\s*(\d+), size=\s*(\d+), .*?name="([^"]+)"')


def read_dump(dump: str):
    lines = dump.splitlines()
    header = dict(row.split(': ', 1) for row in lines if re.match(r'^[a-z-]+: ', row))
    if (header.get('label'), header.get('unit'), header.get('sector-size')) != ('gpt', 'sectors', '512'):
        raise ValueError('expected a 512-byte GPT dump')
    entries = [(i, ENTRY.match(row)) for i, row in enumerate(lines) if row.startswith('/')]
    if not entries or any(match is None for _, match in entries):
        raise ValueError('unrecognized partition entry')
    first = int(header['first-lba'])
    last = int(header['last-lba'])
    for _, match in entries:
        start, size = int(match[2]), int(match[3])
        if not (size > 0 and first <= start <= start + size - 1 <= last):
            raise ValueError('overlapping or out-of-range GPT entry')
        first = start + size
    names = tuple(match[4] for _, match in entries)
    if len(names) != len(set(names)):
        raise ValueError('duplicate GPT label')
    return lines, header, entries, names


def plan(dump: str, application_uuid: uuid.UUID) -> str:
    lines, header, entries, names = read_dump(dump)
    if names[-8:] != STORAGE_LABELS or 'RSH_APPS' in names:
        raise ValueError('expected existing A/B layout ending with one RSH_AUDIO')

    index, audio = entries[-1]
    start, size = int(audio[2]), int(audio[3])
    remaining = size - APP_SECTORS
    if start % SECTORS_PER_MIB or remaining % SECTORS_PER_MIB or remaining < 256 * SECTORS_PER_MIB:
        raise ValueError('recordings must retain at least 256 MiB on aligned boundaries')
    if f'type={LINUX_FILESYSTEM}' not in lines[index]:
        raise ValueError('expected a Linux recordings partition')
    partition = re.fullmatch(re.escape(header['device']) + r'(p?)(\d+)', audio[1])
    if partition is None or int(partition[2]) >= 128 or application_uuid.int == 0:
        raise ValueError('no valid next GPT entry')
    next_node = f"{header['device']}{partition[1]}{int(partition[2]) + 1}"
    if next_node in {match[1] for _, match in entries} or str(application_uuid).casefold() in dump.casefold():
        raise ValueError('duplicate GPT node or UUID')

    lines[index] = lines[index][:audio.start(3)] + str(remaining) + lines[index][audio.end(3):]
    lines.insert(index + 1, f'{next_node} : start={start + remaining}, size={APP_SECTORS}, '
                            f'type={LINUX_FILESYSTEM}, uuid={str(application_uuid).upper()}, name="RSH_APPS"')
    return '\n'.join(lines) + '\n'


def plan_expanded(dump: str) -> str:
    """Plan the 4 GB migration, preserving the identities of all retained partitions."""
    lines, header, entries, names = read_dump(dump)
    if not 6_835_938 <= int(header['last-lba']) + 34 <= 8_388_608:
        raise ValueError('the expanded layout applies to the 4 GB profile only')
    for labels in (STORAGE_LABELS + ('RSH_APPS',), tuple(EXPANDED_4GB)):
        if names[-len(labels):] == labels:
            break
    else:
        raise ValueError('expected a layout with a dedicated application partition')
    tail = entries[-len(labels):]
    cursor = int(tail[0][1][2])
    previous_end = int(tail[-1][1][2]) + int(tail[-1][1][3])
    if cursor % SECTORS_PER_MIB or cursor + sum(EXPANDED_4GB.values()) * SECTORS_PER_MIB > previous_end:
        raise ValueError('the existing aligned A/B area cannot hold the expanded layout')
    # The migration must stay inside a contiguous existing managed extent.
    for (_, prev), (_, next_entry) in zip(tail, tail[1:]):
        if int(prev[2]) + int(prev[3]) != int(next_entry[2]):
            raise ValueError('the managed A/B extent is not contiguous')
    for index, match in tail:
        row = lines[index]
        if f'type={LINUX_FILESYSTEM}' not in row:
            raise ValueError('expected a Linux filesystem type in the managed A/B extent')
        if match[4] == 'RSH_AUDIO':
            lines[index] = None
            continue
        sectors = EXPANDED_4GB[match[4]] * SECTORS_PER_MIB
        lines[index] = f'{row[:match.start(2)]}{cursor}, size={sectors}{row[match.end(3):]}'
        cursor += sectors
    return '\n'.join(row for row in lines if row is not None) + '\n'


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('input', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--expand-system-slots', action='store_true',
                        help='plan 4 GB offline migration to 1 GiB A/B and 832 MiB apps without local recordings')
    args = parser.parse_args()
    original = args.input.read_text(encoding='utf-8')
    rendered = plan_expanded(original) if args.expand_system_slots else plan(original, uuid.uuid4())
    with args.output.open('x', encoding='utf-8', newline='\n') as output:
        output.write(rendered)


if __name__ == '__main__':
    main()
