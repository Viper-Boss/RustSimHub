#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Check a public P6T output against the locked boot and Debian package.

Only the two explicit directories are inputs. Private firmware, device paths,
archives of device backups and installation decisions are outside this tool.
"""
import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import stat
import subprocess
import tarfile
import tempfile
import tomllib

from audit import Directory, Invalid, Missing, fdt_compatible, need, parse_json

ROOT = Path(__file__).resolve().parents[2]
TOOLS = ROOT / 'tools'
BASE = runpy.run_path(str(TOOLS / 'rebuild-base-kernel.py'))
BOOT = runpy.run_path(str(TOOLS / 'verify-audio-boot-recipe.py'))
MIB = 1024 * 1024


def sha(data):
    return hashlib.sha256(data).hexdigest()


def digest(data):
    return dict(bytes=len(data), sha256=sha(data))


def dependencies(data, paths):
    rows = {}
    for line in data.decode('ascii').splitlines():
        key, sep, rest = line.partition(':')
        deps = rest.split()
        need(sep and key in paths and key not in rows and key not in deps
             and len(set(deps)) == len(deps) and set(deps) <= paths, 'dependency_row')
        rows[key] = set(deps)
    need(set(rows) == paths, 'dependency_coverage')
    return rows


def check_inventory(directory, modules):
    """Refuse extra modules and redirected trees without opening their files."""
    seen = set()
    expected_dirs = {str(p) for name in modules for p in Path(name).parents}
    for parent, dirs, files, fd in os.fwalk('packaged-modules', dir_fd=directory.fd):
        prefix = Path(parent).relative_to('packaged-modules')
        for name in dirs:
            need(str(prefix/name) in expected_dirs and
                 stat.S_ISDIR(os.stat(name, dir_fd=fd, follow_symlinks=False).st_mode),
                 'module_directory')
        for name in files:
            key = str(prefix/name)
            need(key in modules, 'unexpected_module')
            seen.add(key)
    need(seen == set(modules), 'module_inventory')


def package_metadata(archive, release, modules):
    wanted = {
        'boot/config-' + release: '.config',
        'boot/vmlinuz-' + release: 'arch/arm64/boot/Image.gz',
        'boot/System.map-' + release: 'System.map',
    }
    for name in ('modules.builtin', 'modules.builtin.modinfo', 'modules.order', 'modules.dep'):
        wanted[f'lib/modules/{release}/{name}'] = name
    for board in ('ufi001c', 'ufi003'):
        dtb = f'qcom/msm8916-thwc-{board}.dtb'
        wanted[f'usr/lib/linux-image-{release}/{dtb}'] = 'arch/arm64/boot/dts/' + dtb
    metadata, modes = {}, set()
    prefix = f'lib/modules/{release}/kernel/'
    with tarfile.open(fileobj=io.BytesIO(archive), mode='r|*') as src:
        for member in src:
            name = member.name.removeprefix('./')
            if name not in wanted and not name.endswith('.ko'):
                continue
            need(member.isfile() and member.mode == 0o644 and member.uid == member.gid == 0,
                 'package_permissions')
            if name.endswith('.ko'):
                need(name.startswith(prefix), 'package_module')
                modes.add(name[len(prefix):])
            else:
                key = wanted[name]
                need(key not in metadata and 0 < member.size <= 32*MIB, 'package_metadata')
                metadata[key] = src.extractfile(member).read()
    need(set(metadata) == set(wanted.values()) and modes == set(modules), 'package_inventory')
    return metadata


def check_report(report, profile, count):
    need(report['kind'] == 'independent-fixed-base-kernel-rebuild'
         and all(report[key] == profile[key] for key in ('source_commit', 'source_tree', 'kernel_release'))
         and all(report[key] is True for key in ('passed', 'source_unchanged', 'image_byte_identical',
                                                 'compressed_kernel_byte_identical', 'packaged_modules_byte_identical'))
         and count == profile['stock_module_count'] == report['packaged_module_count']
         == report['stock_module_count'] == 681, 'build_context')


def check_board(data, board):
    need(fdt_compatible(data) == ['thwc,' + board, 'qcom,msm8916'], 'wrong_board')


def run_kmod(root, release, paths, expected):
    dest = root/'lib/modules'/release
    command = ['/usr/sbin/depmod', '-C', '/dev/null', '-b', str(root),
               '-e', '-F', str(root/'System.map'), release]
    result = subprocess.run(command, capture_output=True, check=True, timeout=60)
    need(not result.stderr, 'unresolved_symbols')
    rows = dependencies((dest/'modules.dep').read_bytes(), paths)
    need(rows == dependencies(expected, paths), 'dependency_mismatch')
    # Read the actual ELF metadata on private, already hash-checked copies.
    firmware, licenses = set(), set()
    for field in ('vermagic', 'license', 'firmware'):
        values = subprocess.run(['/usr/sbin/modinfo', '-F', field, *sorted(paths)],
                                cwd=dest, capture_output=True, check=True, timeout=45)
        need(not values.stderr, 'module_metadata')
        lines = values.stdout.decode('utf-8').splitlines()
        if field == 'vermagic':
            need(len(lines) == len(paths) and
                 all(line.strip() == release + ' SMP preempt mod_unload aarch64' for line in lines),
                 'module_vermagic')
        elif field == 'license':
            licenses = set(lines)
            need(licenses <= {'Dual BSD/GPL', 'GPL', 'GPL v2'} and len(lines) >= len(paths),
                 'module_license')
        else:
            firmware = set(filter(None, lines))
    return dict(dependency_rows=len(rows), dependency_edges=sum(map(len, rows.values())),
                unresolved_symbols=0, module_license_types=sorted(licenses),
                distinct_firmware_declarations=len(firmware))


def check(build, reference):
    profile_data = (ROOT/'firmware/kernel/base-build-profile.json').read_bytes()
    profile = parse_json(profile_data)
    lock = parse_json((ROOT/'firmware/kernel/upstream-source.lock.json').read_bytes())
    system = parse_json((ROOT/'firmware/base-system.lock.json').read_bytes())['kernel']
    board = tomllib.loads((ROOT/'firmware/board.toml').read_text())
    release = profile['kernel_release']
    need(release == board['kernel_release'] == system['release'] and
         lock['commit'] == profile['source_commit'] == board['immutable_content']['kernel_source_commit']
         and lock['commit_tree'] == profile['source_tree'] == board['immutable_content']['kernel_source_git_tree'],
         'source_context')
    deb = next(a for a in lock['assets'] if a['name'].startswith('linux-image-'))
    with Directory(build) as source, Directory(reference) as assets, tempfile.TemporaryDirectory() as temp:
        root = Path(temp)
        report = parse_json(source.read('BUILD-REPORT.json', MIB, expected_mode=0o600))
        packaged = parse_json(source.read('PACKAGED-MODULES.json', MIB, expected_mode=0o600))
        need(report['profile_sha256'] == sha(profile_data)
             and report['builder_sha256'] == sha((TOOLS/'rebuild-base-kernel.py').read_bytes()),
             'builder_context')
        data = assets.read(deb['name'], 32*MIB)
        need(len(data) == deb['bytes'] and sha(data) == deb['sha256'], 'wrong_deb')
        archive = BASE['debian_data_member'](data)
        modules = BASE['module_archive'](archive, release)
        check_report(report, profile, len(modules))
        metadata = package_metadata(archive, release, modules)
        check_inventory(source, modules)
        need(packaged['passed'] is True and packaged['raw_modules_unchanged'] is True and
             len(packaged['modules']) == len(modules) and
             {row['path']: row for row in packaged['modules']} ==
             {key: dict(path=key, byte_identical=True, **value) for key, value in modules.items()},
             'module_report')

        def output(name):
            mode = 0o755 if name == 'vmlinux' else 0o644
            return source.read('build/' + name, 64*MIB, expected_mode=mode)

        need(output('include/config/kernel.release') == (release+'\n').encode(), 'kernel_release')
        boot = root/'upstream.img'
        boot.write_bytes(assets.read('boot.img', 32*MIB))
        image, kernel = BASE['reference_kernel'](boot, lock)
        for key, value in [('arch/arm64/boot/Image', image), ('arch/arm64/boot/Image.gz', kernel)]:
            need(output(key) == value and report['outputs'][key] == digest(value), 'kernel_bytes')
        need(sha(image) == profile['image_sha256'] and sha(kernel) == profile['compressed_sha256']
             and sha(metadata['.config']) == profile['configuration_sha256'], 'kernel_profile')
        for key in ('vmlinux', 'Module.symvers'):
            need(digest(output(key)) == report['outputs'][key], 'build_metadata')
        deps = metadata.pop('modules.dep')
        order = output('modules.order').decode('ascii').splitlines()
        expected_order = [('kernel/' + name.removesuffix('.o') + '.ko') for name in order]
        need(len(order) == len(modules) and all(name.endswith('.o') for name in order)
             and expected_order == metadata.pop('modules.order').decode('ascii').splitlines(),
             'module_order')
        for key, value in metadata.items():
            need(output(key) == value, 'package_mismatch')
        boards = {}
        for name in ('ufi001c', 'ufi003'):
            value = metadata[f'arch/arm64/boot/dts/qcom/msm8916-thwc-{name}.dtb']
            check_board(value, name)
            boards[name] = sha(value)
        audio = root/'audio.dtb'
        audio.write_bytes(assets.read('audio.dtb', 128*1024))
        check_board(audio.read_bytes(), 'ufi003')
        recipe = BOOT['verify'](boot, audio, root/'boot-report.json')
        need(recipe['passed'] and recipe['zero_padded_sha256'] == system['boot_img_sha256'], 'board_boot')
        dest = root/'lib/modules'/release
        dest.mkdir(parents=True)
        (root/'System.map').write_bytes(metadata['System.map'])
        for name in ('modules.builtin', 'modules.builtin.modinfo'):
            (dest/name).write_bytes(metadata[name])
        (dest/'modules.order').write_text('\n'.join(expected_order)+'\n')
        for key, wanted in modules.items():
            value = source.read('packaged-modules/' + key, 32*MIB, expected_mode=0o644)
            need(digest(value) == wanted, 'module_bytes')
            path = dest/'kernel'/key
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(value)
        result = run_kmod(root, release, {'kernel/'+key for key in modules}, deps)
        return dict(public_batch_verified=True, kernel_release=release, dtb_sha256=boards,
                    stock_modules_verified=len(modules), board_boot_sha256=recipe['zero_padded_sha256'],
                    private_firmware_verified=False, redistribution_authorized=False,
                    board_boot_verified=False, flash_allowed=False, release_ready=False, **result)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--build', type=Path, required=True)
    parser.add_argument('--reference', type=Path, required=True)
    args = parser.parse_args()
    try:
        need(os.geteuid() != 0, 'ordinary_user_required')
        result = check(args.build, args.reference)
    except (Invalid, Missing, OSError, KeyError, TypeError, ValueError, subprocess.SubprocessError,
            tarfile.TarError, StopIteration) as error:
        print(json.dumps(dict(public_batch_verified=False, flash_allowed=False,
                              reason=str(error) if isinstance(error, Invalid) else 'input_or_tool')))
        return 1
    print(json.dumps(result, indent=2))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
