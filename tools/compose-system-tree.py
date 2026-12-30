#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Compose an internal system tree from verified base/application inputs. No flashing."""
import argparse
import hashlib
import importlib.util
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'tools/rootfs/scripts'))
import rootfs_tools as base_tools
from application_package import verify_package, application_files, checked as application_checked
import audio_modules
from arm_build_manifest import elf, regular, sha, unique
sys.path.insert(0,str(ROOT/'tools/firstboot-ap'))
import firstboot_ap
sys.path.insert(0,str(ROOT/'tools/system'))
import web_boot_order
import offline_profile
from build_ab_boot_candidate import BOOT_BYTES, check_arm64_selector

NAMES = ('rustsimhub-core', 'simhubctl', 'rustsimhub-edge', 'rustsimhub-update',
         'rustsimhub-recovery', 'rustsimhub-migrate')


def git(*args):
    return subprocess.check_output(['git', '-c', 'safe.directory='+str(ROOT), '-C', str(ROOT), *args])


def directory(path, mode, exist_ok=False):
    try:
        path.mkdir(mode=mode)
    except FileExistsError:
        if not exist_ok:
            raise
        assert not path.is_symlink() and path.is_dir()
    else:
        # mkdir's mode is masked by the caller's umask. Only newly created
        # directories receive this public/system mode; preserve base privacy.
        path.chmod(mode)


def destination(root, relative):
    path = pathlib.PurePosixPath(relative)
    assert not path.is_absolute() and '..' not in path.parts
    # No overlay pathname may traverse a pre-existing symlink in the base.
    current = root
    for part in path.parts[:-1]:
        current /= part
        assert not current.is_symlink(), 'Overlay parent is a symlink'
        directory(current, 0o755, exist_ok=True)
    target = current / path.name
    assert not target.is_symlink(), 'Overlay target is a symlink'
    return target


def write_metadata(root, relative, value):
    target = destination(root, relative)
    target.write_text(json.dumps(value, indent=2)+'\n')
    target.chmod(0o644)


def publish_application(root, signed, release, source, schema):
    """Publish one verified fixed group into a fresh offline tree, then reverify.

    This neither enables forwarding nor proves that its runtime/data can roll
    back. The caller separately checks updater support before composition.
    """
    public = application_checked(release, 32)
    app = verify_package(signed, release, source, schema=schema)
    names = application_files(app['format'])
    package = root/'usr/share/rustsimhub/factory-app'
    assert not package.exists() and not package.is_symlink(), 'Factory application destination must be fresh'
    for name in (*names, 'manifest.json', 'manifest.sig'):
        target = destination(root, 'usr/share/rustsimhub/factory-app/'+name)
        shutil.copyfile(signed/name, target)
        os.chown(target, 0, 0)
        target.chmod(0o555 if name in names[:-1] else 0o444)
    target = destination(root, 'usr/share/rustsimhub/release.public')
    assert not target.exists(), 'Release key destination must be fresh'
    shutil.copyfile(release, target)
    os.chown(target, 0, 0)
    target.chmod(0o444)
    assert application_checked(target, 32) == public, 'Release key changed during copy'
    copied = verify_package(package, target, source, schema=schema)
    assert copied == app, 'Signed package changed during copy'
    return app


USAGE_CHECKIN = 'rustsimhub-usage-checkin'
USAGE_CHECKIN_NOTICES = 'THIRD-PARTY-NOTICES.txt'
USAGE_CHECKIN_MODULE = 'tools/nkn-usage-checkin/'


def check_usage_isolation(unit):
    control = '/var/lib/rustsimhub/rustsimhub-v1/core/state/usage-checkin-control'
    lines = [s.strip() for s in unit.decode('utf-8').splitlines()]
    expected = {
        'ConditionPathIsDirectory': control,
        'ConditionPathExists': '!'+control+'/disabled',
        'InaccessiblePaths': '/run/rustsimhub /var/lib/rustsimhub',
        'BindReadOnlyPaths': control+':/run/rustsimhub-usage-control',
        'DynamicUser': 'yes',
        'ProtectSystem': 'strict',
    }
    for key, value in expected.items():
        entries = [s.partition('=')[2].strip() for s in lines if s.partition('=')[0].strip() == key]
        if key == 'ConditionPathExists':
            assert entries == ['/var/lib/rustsimhub/rustsimhub-v1/system/installation.complete', value]
        else:
            assert entries == [value], 'missing or ambiguous statistics isolation: '+key
    assert not any(s.partition('=')[0].strip() in ('BindPaths', 'ReadWritePaths') for s in lines)


def install_usage_checkin(tree, artifacts, revision, application):
    manifest = json.loads(regular(artifacts/'build.json', 8192), object_pairs_hook=unique)
    assert type(manifest['format']) is int and manifest['format'] == 1
    assert manifest['revision'] == application['revision'] == revision
    assert manifest['source_archive_sha256'] == application['source_archive_sha256']
    assert manifest['target'] == 'linux/arm64' and manifest['go_version'] == 'go1.25.7'
    assert set(manifest['artifact_sha256']) == {USAGE_CHECKIN, USAGE_CHECKIN_NOTICES}
    executable = regular(artifacts/USAGE_CHECKIN)
    notices = regular(artifacts/USAGE_CHECKIN_NOTICES, 1024*1024)
    assert sha(executable) == manifest['artifact_sha256'][USAGE_CHECKIN]
    assert sha(notices) == manifest['artifact_sha256'][USAGE_CHECKIN_NOTICES]
    elf(executable)
    for location in ('var/lib/'+USAGE_CHECKIN, 'var/lib/private/'+USAGE_CHECKIN,
                     'etc/systemd/system/timers.target.wants/'+USAGE_CHECKIN+'.timer'):
        assert not os.path.lexists(tree/location), 'generic images must start with the reporter off and no statistics identity'
    outputs = [
        ('usr/local/libexec/'+USAGE_CHECKIN, executable, 0o555),
        ('usr/share/doc/'+USAGE_CHECKIN+'/'+USAGE_CHECKIN_NOTICES, notices, 0o444),
    ]
    for suffix in ('.service', '.timer'):
        name = USAGE_CHECKIN+suffix
        data = git('show', revision+':'+USAGE_CHECKIN_MODULE+name)
        if suffix == '.service':
            check_usage_isolation(data)
        outputs.append(('etc/systemd/system/'+name, data, 0o644))
    for path, data, mode in outputs:
        target = destination(tree, path)
        with target.open('xb') as stream:
            stream.write(data)
        os.chown(target, 0, 0)
        target.chmod(mode)
    return {'build': manifest, 'enabled': False}


def group_member(root, group, member):
    for file, index in [('group', 3), ('gshadow', 3)]:
        path = root / 'etc' / file
        rows = path.read_text().splitlines()
        matches = [i for i, line in enumerate(rows) if line.startswith(group+':')]
        assert len(matches) == 1
        i = matches[0]
        fields = rows[i].split(':')
        fields[index] = ','.join(sorted(set(filter(None, fields[index].split(','))) | {member}))
        rows[i] = ':'.join(fields)
        path.write_text('\n'.join(rows)+'\n')


def install_ab(tree, boot_build, selector, overlay_hashes):
    """Install an offline-verified boot companion without enabling legacy mode."""
    report = json.loads((boot_build / 'AB-BOOT-CANDIDATE.json').read_text())
    assert report.get('kind') == 'internal-ab-boot-candidate'
    assert all(report.get(key) is False for key in ('board_boot_verified', 'flash_allowed', 'release_ready'))
    assert report.get('initramfs_readback') is True and report.get('boot_bytes') == BOOT_BYTES
    boot = boot_build / 'boot.ab-candidate.img'
    assert boot.is_file() and not boot.is_symlink() and boot.stat().st_size == BOOT_BYTES
    assert base_tools.sha256_file(boot) == report['boot_sha256']
    assert selector.is_file() and not selector.is_symlink() and selector.stat().st_size <= 2**20
    data = selector.read_bytes()
    check_arm64_selector(data)
    assert hashlib.sha256(data).hexdigest() == report['selector_sha256']
    target = destination(tree, 'usr/libexec/rustsimhub/rustsimhub-ab-select')
    target.write_bytes(data)
    os.chown(target, 0, 0)
    target.chmod(0o555)

    def replace(relative, old, new):
        path = destination(tree, relative)
        prior = path.read_text()
        assert prior.count(old) == 1
        value = prior.replace(old, new).encode()
        path.write_bytes(value)
        overlay_hashes[relative] = hashlib.sha256(value).hexdigest()

    replace('etc/systemd/system/var-lib-rustsimhub.mount', '/by-partlabel/NSHSTATE', '/by-partlabel/RSH_CONFIG')
    replace('etc/ssh/sshd_config.d/20-rustsimhub.conf', '/system/ssh-host/key', '/keys/ssh-host/key')
    drops = {
        'rustsimhub-firstboot.service.d/60-ab-storage.conf':
            '[Unit]\nRequires=rustsimhub-ab-storage.service\nAfter=rustsimhub-ab-storage.service\n',
        'rustsimhub-ssh-prepare.service.d/60-ab-keys.conf':
            '[Service]\nReadWritePaths=/var/lib/rustsimhub/rustsimhub-v1/keys\n',
    }
    # systemd cannot infer the mount performed inside the storage oneshot.
    # The mount drop-in stays dormant until web uploads are explicitly installed.
    for relative, source in web_boot_order.ORDER.items():
        drops[relative] = (web_boot_order.PROFILE / source).read_text()
    for name, content in drops.items():
        relative = 'etc/systemd/system/' + name
        file = destination(tree, relative)
        with file.open("x") as output:
            output.write(content)
        os.chown(file, 0, 0)
        file.chmod(0o644)
        overlay_hashes[relative] = hashlib.sha256(content.encode()).hexdigest()
    timer = destination(tree, 'etc/systemd/system/timers.target.wants/rustsimhub-ab-health.timer')
    timer.symlink_to('../rustsimhub-ab-health.timer')
    early = destination(tree, 'etc/systemd/system/sysinit.target.wants/rustsimhub-ab-health.timer')
    early.symlink_to('../rustsimhub-ab-health.timer')
    for target_name, unit in [('timers', 'rustsimhub-device-health.timer'),
                              ('shutdown', 'rustsimhub-shutdown-watch.service')]:
        link = destination(tree, f'etc/systemd/system/{target_name}.target.wants/{unit}')
        link.symlink_to('../' + unit)
    write_metadata(tree, 'usr/share/rustsimhub/ab-system.json', report)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--offline-profile', type=pathlib.Path, metavar='SOURCE.tar',
                        help='Audit inert ARM payloads only. Not an installable or signed image.')
    for name in ('base', 'artifacts', 'out'):
        parser.add_argument('--'+name, type=pathlib.Path, required=True)
    for name in ('signed-application','release-public','updater-artifacts'):
        parser.add_argument('--'+name,type=pathlib.Path)
    parser.add_argument('--native-artifacts', type=pathlib.Path, help='Explicit same-source worker provenance; never inferred from an older signed payload')
    parser.add_argument('--audio-modules', type=pathlib.Path, help='Exactly 22 source-locked UFI003 modules; required with Native')
    parser.add_argument('--status-led-artifacts', type=pathlib.Path, help='Separately source-locked ARM status indicator build')
    parser.add_argument('--network-agent-artifacts', type=pathlib.Path, help='Explicit source-locked network monitor and monthly guard build')
    parser.add_argument('--usage-checkin-artifacts', type=pathlib.Path,
                        help='Same-source optional NKN installation statistics binary; shipped disabled')
    parser.add_argument('--firstboot-ap-artifacts',type=pathlib.Path,help='Explicit generic firstboot AP v1 layer; creates no identity/credentials in the image')
    parser.add_argument('--ab-boot-candidate', type=pathlib.Path, help='Verified internal A/B boot candidate directory')
    parser.add_argument('--ab-selector', type=pathlib.Path, help='ARM64 selector whose SHA-256 matches the boot candidate')
    args = parser.parse_args()
    if args.offline_profile:
        if (not __debug__ or any((args.signed_application, args.release_public, args.updater_artifacts,
                                  args.native_artifacts, args.audio_modules, args.status_led_artifacts,
                                  args.usage_checkin_artifacts, args.firstboot_ap_artifacts,
                                  args.ab_boot_candidate, args.ab_selector, args.network_agent_artifacts))):
            parser.error('Offline profile is exclusive and requires normal interpreter checks')
        args.network_agent_artifacts = args.artifacts
    assert bool(args.ab_boot_candidate) == bool(args.ab_selector), 'A/B requires boot and selector together'
    assert not args.ab_boot_candidate or args.native_artifacts, 'A/B requires the complete signed application and native layers'
    startup = bool(args.signed_application)
    assert not args.usage_checkin_artifacts or startup, 'Usage statistics require a verified factory application'
    assert not args.firstboot_ap_artifacts or startup,'Firstboot AP requires a verified factory application'
    assert not args.native_artifacts or startup
    assert bool(args.native_artifacts) == bool(args.audio_modules), 'Native and its pinned kernel audio layer must be supplied together'
    assert all((args.signed_application,args.release_public,args.updater_artifacts)) or not any((args.signed_application,args.release_public,args.updater_artifacts))
    if sys.platform != 'linux' or os.geteuid() != 0:
        parser.error('Linux root is required to preserve numeric owners')
    if args.out.exists() or args.out.is_symlink():
        parser.error('Output must be a new directory; failed output is retained')
    assert not git('status', '--porcelain', '--', 'firmware/system', 'firmware/base-system.lock.json',
                   'tools/compose-system-tree.py', 'tools/system/offline_profile.py', 'tools/arm_build_manifest.py',
                   'licenses/Opus-COPYING.txt', 'tools/application_package.py', 'tools/audio_modules.py',
                   'firmware/kernel/audio', 'tools/rootfs', 'tools/firstboot-ap',
                   'tools/nkn-usage-checkin', 'tools/system/build_ab_boot_candidate.py',
                   'native/ab-boot-control').strip(), 'Commit composition inputs first'
    revision = git('rev-parse', 'HEAD').decode().strip()
    base = args.base.resolve(strict=True)
    manifest = json.loads((base / 'ROOTFS-MANIFEST.json').read_text())
    assert manifest['kind'] == 'rustsimhub-ufi003-rootfs-base' and manifest['release_input'] is True
    # Git's committed bytes are authoritative, including its LF normalization.
    lock_sha = hashlib.sha256(git('show', revision+':firmware/base-system.lock.json')).hexdigest()
    assert manifest['lock']['sha256'] == lock_sha
    assert manifest['tree_sha256'] == base_tools.tree_hash(base / 'rootfs')[0]
    artifacts = args.artifacts.resolve(strict=True)
    if args.offline_profile:
        build = offline_profile.check(artifacts, revision, args.offline_profile)
    else:
        build = json.loads((artifacts / 'build.json').read_text())
        if 'offline_only' in build:
            parser.error('Offline inputs may only be used with --offline-profile')
    assert build['target'] == 'aarch64-unknown-linux-gnu' and build['development_fixtures'] is False
    assert re.fullmatch('[a-f0-9]{40}', build['revision'])
    assert re.fullmatch('[a-f0-9]{64}', build['source_archive_sha256'])
    for name in NAMES:
        path = artifacts / name
        assert path.is_file() and not path.is_symlink()
        assert base_tools.sha256_file(path) == build['artifact_sha256'][name]
        header = subprocess.check_output(['readelf', '-h', str(path)], text=True)
        assert 'AArch64' in header
    if startup:
        signed = args.signed_application.resolve(strict=True)
        release = args.release_public.resolve(strict=True)
        app = verify_package(signed,release,build['source_archive_sha256'],schema=build.get('database_schema',5))
        for name in ('rustsimhub-core','simhubctl','rustsimhub-edge') + (('rustsimhub-forwarder',) if app['format']==2 else ()):
            assert base_tools.sha256_file(signed/name)==build['artifact_sha256'][name]
        updater = args.updater_artifacts.resolve(strict=True)
        verifier = json.loads((updater/'build.json').read_text())
        assert verifier.get('database_schema',5)==build.get('database_schema',5),'Updater and application schema contract differ'
        assert verifier['target']=='aarch64-unknown-linux-gnu' and verifier['development_fixtures'] is False
        assert verifier.get('boot_runtime_selection_supported') is True,'Updater lacks the boot group selection contract'
        if app['format']==2:
            assert verifier.get('forwarding_application_format_supported') is True,'Updater lacks fixed forwarding application support'
        assert verifier.get('local_installation_preparation_supported') is True,'Immutable Edge lacks atomic initialization'
        assert base_tools.sha256_file(updater/'rustsimhub-edge')==verifier['artifact_sha256']['rustsimhub-edge']
        assert base_tools.sha256_file(updater/'rustsimhub-update')==verifier['artifact_sha256']['rustsimhub-update']
        assert 'AArch64' in subprocess.check_output(['readelf','-h',str(updater/'rustsimhub-update')],text=True)
        if args.native_artifacts:
            native = args.native_artifacts.resolve(strict=True)
            media_build = json.loads((native/'build.json').read_text())
            assert media_build['revision'] == build['revision'] and media_build['source_archive_sha256'] == build['source_archive_sha256']
            assert media_build['target'] == 'aarch64-unknown-linux-gnu' and media_build.get('worker_control_supported') is True and media_build['exit_code'] == 0
            assert media_build.get('platform_audio_routes_supported') is True, 'Native lacks the fixed platform route initializer'
            assert verifier.get('media_installation_preparation_supported') is True, 'Immutable setup lacks the media installation profile'
            assert base_tools.sha256_file(native/'rustsimhub-audio-alsa') == media_build['binary_sha256'] == base_tools.sha256_file(signed/'rustsimhub-audio-alsa')
    if args.audio_modules:
        audio_profile, _ = audio_modules.profile()
        audio_modules.verify_artifacts(args.audio_modules, audio_profile)
    led_build = None
    led_binary = None
    if args.status_led_artifacts:
        led = args.status_led_artifacts.resolve(strict=True)
        led_build = json.loads((led/'build.json').read_text())
        assert led_build['revision'] == revision
        assert led_build['target'] == 'aarch64-unknown-linux-gnu'
        led_binary = led / 'rustsimhub-status-led'
        assert led_binary.is_file() and not led_binary.is_symlink(), 'Missing rustsimhub-status-led binary in --status-led-artifacts'
        assert base_tools.sha256_file(led_binary) == led_build['binary_sha256'], 'rustsimhub-status-led SHA-256 mismatch'
        assert 'AArch64' in subprocess.check_output(['readelf','-h',str(led_binary)],text=True)
    elif 'rustsimhub-status-led' in build['artifact_sha256']:
        led_binary = artifacts / 'rustsimhub-status-led'
        assert led_binary.is_file() and not led_binary.is_symlink(), 'Missing rustsimhub-status-led binary in artifacts'
        led_sha = build['artifact_sha256']['rustsimhub-status-led']
        assert base_tools.sha256_file(led_binary) == led_sha, 'rustsimhub-status-led SHA-256 mismatch'
        assert 'AArch64' in subprocess.check_output(['readelf','-h',str(led_binary)],text=True)
        led_build = {'source': 'artifacts', 'revision': build['revision'], 'target': build['target'], 'binary_sha256': led_sha}
    elif startup:
        raise AssertionError('Delivery build requires rustsimhub-status-led binary and digest (via --status-led-artifacts or artifacts/build.json)')
    network_build = None
    if args.network_agent_artifacts:
        network = args.network_agent_artifacts.resolve(strict=True)
        network_build = build if args.offline_profile else json.loads((network/'build.json').read_text())
        assert network_build['revision'] == revision and network_build['target'] == 'aarch64-unknown-linux-gnu'
        assert base_tools.sha256_file(network/'rustsimhub-network-agent') == network_build['artifact_sha256']['rustsimhub-network-agent']
        assert 'AArch64' in subprocess.check_output(['readelf','-h',str(network/'rustsimhub-network-agent')],text=True)
    directory(args.out, 0o700)
    output = args.out.resolve(strict=True)
    try:
        subprocess.run(['cp', '-a', '--reflink=auto', str(base / 'rootfs'), str(output / 'rootfs')], check=True)
        tree = output / 'rootfs'
        audio_layer = audio_modules.install(tree, args.audio_modules) if args.audio_modules else None
        for name, number, home in [('rustsimhub-core', 986, '/var/lib/rustsimhub'),
                                   ('rustsimhub-edge', 985, '/nonexistent'),
                                   ('rustsimhub-media', 984, '/nonexistent')]:
            base_tools.ensure_service_user(tree, name, number, number, home)
        groups = (tree / 'etc/group').read_text().splitlines()
        assert not any(line.split(':')[0] == 'rustsimhub-ipc' or line.split(':')[2] == '987' for line in groups)
        base_tools._edit_lines(tree / 'etc/group', 'rustsimhub-ipc', 'rustsimhub-ipc:x:987:', 0o644)
        base_tools._edit_lines(tree / 'etc/gshadow', 'rustsimhub-ipc', 'rustsimhub-ipc:!::', 0o640)
        for member in ('rustsimhub-core', 'rustsimhub-edge', 'rustsimhub-media'):
            group_member(tree, 'rustsimhub-ipc', member)
        group_member(tree, 'audio', 'rustsimhub-media')
        prefix = 'firmware/system/overlay/'
        paths = git('ls-tree', '-r', '--name-only', '-z', revision, '--', prefix).decode().split('\0')
        overlay_hashes = {}
        for name in filter(None, paths):
            row = git('ls-tree', revision, '--', name).decode()
            assert row.startswith('100644 ')
            relative = name[len(prefix):]
            data = git('show', revision+':'+name)
            target = destination(tree, relative)
            target.write_bytes(data)
            os.chown(target, 0, 0)
            mode = 0o755 if relative.startswith('usr/local/libexec/') else 0o644
            if relative.endswith('.nmconnection'):
                mode = 0o600
            target.chmod(mode)
            overlay_hashes[relative] = hashlib.sha256(data).hexdigest()
        if led_build:
            target = destination(tree, 'usr/libexec/rustsimhub/rustsimhub-status-led')
            shutil.copyfile(led_binary, target)
            os.chown(target, 0, 0); target.chmod(0o555)
            assert base_tools.sha256_file(target) == led_build['binary_sha256']
        else:
            # Never ship an enabled/auto unit without its executable.
            unit = tree / 'etc/systemd/system/rustsimhub-status-led.service'
            if unit.exists():
                unit.unlink()
        if network_build:
            target = destination(tree, 'usr/libexec/rustsimhub/rustsimhub-network-agent')
            shutil.copyfile(network/'rustsimhub-network-agent',target)
            os.chown(target,0,0);target.chmod(0o555)
        else:
            # Do not introduce a boot dependency on an executable that was not supplied.
            (tree/'etc/systemd/system/NetworkManager.service.d/50-rustsimhub-network-guard.conf').unlink()
        usb_share_sha256 = build['artifact_sha256'].get('rustsimhub-usb-share')
        if usb_share_sha256:
            helper = destination(tree, 'usr/libexec/rustsimhub/rustsimhub-usb-share')
            shutil.copyfile(artifacts/'rustsimhub-usb-share', helper)
            assert base_tools.sha256_file(helper) == usb_share_sha256
            assert 'AArch64' in subprocess.check_output(['readelf', '-h', str(helper)], text=True)
            os.chown(helper, 0, 0)
            helper.chmod(0o555)
            relative = 'etc/systemd/system/rustsimhub-usb-dhcp.service.d/50-rustsimhub-usb-share.conf'
            dropin = destination(tree, relative)
            data = git('show', revision+':firmware/system/usb-share/50-rustsimhub-usb-share.conf')
            dropin.write_bytes(data)
            os.chown(dropin, 0, 0)
            dropin.chmod(0o644)
            overlay_hashes[relative] = hashlib.sha256(data).hexdigest()
        slot = 'opt/rustsimhub/factory/'+build['source_archive_sha256']
        for name in (offline_profile.FILES if args.offline_profile else NAMES):
            target = destination(tree, slot+'/'+name)
            shutil.copyfile(artifacts / name, target)
            os.chown(target, 0, 0)
            target.chmod(0o444 if name == offline_profile.NOTICE else 0o555)
            assert base_tools.sha256_file(target) == build['artifact_sha256'][name]
        write_metadata(tree, slot+'/build.json', build)
        if startup:
            published = publish_application(tree,signed,release,build['source_archive_sha256'],build.get('database_schema',5))
            assert published == app
            for name,origin in [('rustsimhub-update',updater),('rustsimhub-migrate',artifacts)]:
                target=destination(tree,'usr/libexec/rustsimhub/'+name)
                shutil.copyfile(origin/name,target);os.chown(target,0,0);target.chmod(0o555)
                assert base_tools.sha256_file(target)==(verifier if name=='rustsimhub-update' else build)['artifact_sha256'][name]
            target=destination(tree,'usr/libexec/rustsimhub/rustsimhub-edge-setup')
            shutil.copyfile(updater/'rustsimhub-edge',target);os.chown(target,0,0);target.chmod(0o555)
            assert base_tools.sha256_file(target)==verifier['artifact_sha256']['rustsimhub-edge']
            verify_package(tree/'usr/share/rustsimhub/factory-app',tree/'usr/share/rustsimhub/release.public',build['source_archive_sha256'],schema=build.get('database_schema',5))
            if args.native_artifacts:
                target = destination(tree, 'usr/libexec/rustsimhub/rustsimhub-audio-platform')
                shutil.copyfile(native/'rustsimhub-audio-alsa', target)
                os.chown(target, 0, 0)
                target.chmod(0o555)
                assert base_tools.sha256_file(target) == media_build['binary_sha256']
            directory(destination(tree,'opt/rustsimhub/versions'), 0o700)
            directory(destination(tree,'opt/rustsimhub/selected'), 0o755)
            directory(destination(tree,'var/lib/rustsimhub-core'), 0o755)
            directory(destination(tree,'var/lib/rustsimhub-edge'), 0o755)
            directory(destination(tree,'var/lib/rustsimhub-media'), 0o755)
        usage_layer = None
        if args.usage_checkin_artifacts:
            usage_layer = install_usage_checkin(
                tree, args.usage_checkin_artifacts.resolve(strict=True), revision, build)
        firstboot_layer = firstboot_ap.install(tree,args.firstboot_ap_artifacts.resolve(strict=True),build['source_archive_sha256'],base_tools.sha256_file(signed/'manifest.json')) if args.firstboot_ap_artifacts else None
        state_mount = destination(tree, 'var/lib/rustsimhub')
        directory(state_mount, 0o700, exist_ok=True)
        assert not any(state_mount.iterdir())
        state_mount.chmod(0o700)
        units = ['rustsimhub-firstboot.service', 'rustsimhub-usb.service', 'rustsimhub-usb-dhcp.service',
                 'rustsimhub-firmware-extract.service',
                 'rustsimhub-device-firmware.service', 'rustsimhub-radio-resume.service']
        mdns_sha256 = build['artifact_sha256'].get('rustsimhub-mdns')
        if mdns_sha256:
            target = destination(tree, 'usr/libexec/rustsimhub/rustsimhub-mdns')
            shutil.copyfile(artifacts/'rustsimhub-mdns', target)
            os.chown(target, 0, 0)
            target.chmod(0o555)
            assert base_tools.sha256_file(target) == mdns_sha256
            units += ['rustsimhub-mdns.service']
        if led_build: units+=['rustsimhub-status-led.service']
        if network_build:
            units += ['rustsimhub-network-agent.service',
                      'rustsimhub-carrier-voice.service',
                      'rustsimhub-sim-sms-storage.timer',
                      'rustsimhub-sim-sms-storage.path']
        if startup:units+=['rustsimhub-generic-install.service','rustsimhub-app.target']
        if firstboot_layer:units+=['rustsimhub-firstboot-ap.service','rustsimhub-firstboot-ap-activation.service']
        for unit in units:
            link = destination(tree, 'etc/systemd/system/multi-user.target.wants/'+unit)
            assert not link.exists()
            link.symlink_to('../'+unit)
        mount = destination(tree, 'etc/systemd/system/local-fs.target.requires/var-lib-rustsimhub.mount')
        assert not mount.exists()
        mount.symlink_to('../var-lib-rustsimhub.mount')
        candidate = {'format': 1, 'kind': 'internal-system-candidate', 'composition_revision': revision,
                     'base_tree_sha256': manifest['tree_sha256'], 'base_lock_sha256': lock_sha,
                     'application_revision': build['revision'], 'application_source_sha256': build['source_archive_sha256'],
                     'application_sha256': build['artifact_sha256'], 'overlay_sha256': overlay_hashes,
                     'flash_allowed': False, 'release_ready': False, 'recovery_verified': False,
                     'app_service_group_installed': startup, 'native_media_installed': bool(args.native_artifacts),
                     'media_configuration_required': bool(args.native_artifacts),
                     'kernel_audio_modules_installed': bool(audio_layer),
                     'board_boot_verified': False, 'private_data_included': False}
        if args.offline_profile:
            candidate['kind'] = 'offline-system-audit'
            candidate['offline_only'] = True
            candidate['inactive_payload_directory'] = slot
            for name in ('network-agent', 'usb-share', 'mdns', 'status-led'):
                binary = 'rustsimhub-' + name
                assert base_tools.sha256_file(tree/'usr/libexec/rustsimhub'/binary) == build['artifact_sha256'][binary]
        if args.ab_boot_candidate:
            candidate['ab_system'] = install_ab(tree, args.ab_boot_candidate, args.ab_selector, overlay_hashes)
        if usage_layer:
            candidate['usage_checkin_layer'] = usage_layer
        candidate['firstboot_ap_layer'] = firstboot_layer
        candidate['firstboot_ap_installed'] = bool(firstboot_layer)
        candidate['status_led_installed'] = bool(led_build)
        candidate['status_led_enabled'] = bool(led_build)
        if led_build:
            assert (tree / 'usr/libexec/rustsimhub/rustsimhub-status-led').is_file()
            assert (tree / 'etc/systemd/system/multi-user.target.wants/rustsimhub-status-led.service').is_symlink()
            candidate['status_led_sha256'] = led_build['binary_sha256']
        candidate['network_agent_installed'] = bool(network_build)
        if network_build: candidate['network_agent_build'] = network_build
        if led_build: candidate['status_led_build'] = led_build
        if startup:
            candidate['factory_manifest_sha256']=base_tools.sha256_file(signed/'manifest.json')
            candidate['release_public_sha256']=base_tools.sha256_file(release)
            candidate['immutable_updater_build']=verifier
            candidate['automatic_update_health_confirmation']=False
            if args.native_artifacts: candidate['native_media_build'] = media_build
        if audio_layer: candidate['kernel_audio_layer'] = audio_layer
        write_metadata(tree, 'usr/share/rustsimhub/system-candidate.json', candidate)
        spec = importlib.util.spec_from_file_location('base_audit', ROOT / 'tools/rootfs/scripts/audit-rootfs.py')
        audit = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(audit)
        findings = audit.audit(tree)
        if findings:
            raise RuntimeError('Candidate generic audit: '+', '.join(findings))
        base_tools.clamp_mtime(tree, manifest['source_date_epoch'])
        candidate['tree_sha256'], candidate['tree_entries'] = base_tools.tree_hash(tree)
        assert base_tools.tree_hash(base / 'rootfs')[0] == manifest['tree_sha256']
        (output / 'SYSTEM-CANDIDATE.json').write_text(json.dumps(candidate, indent=2)+'\n')
        print('Internal board/application tree composed and audited; flash remains prohibited')
    except Exception:
        (output / 'COMPOSITION.FAILED').write_text('Partial output retained; not a usable candidate\n')
        raise


if __name__ == '__main__':
    main()
