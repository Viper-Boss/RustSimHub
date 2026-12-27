# SPDX-License-Identifier: AGPL-3.0-only
"""Reviewed fixed argv inventory. No glob-based command discovery or shell."""
from dataclasses import dataclass


@dataclass(frozen=True)
class Check:
    name: str
    group: str
    argv: tuple
    timeout: int = 180
    requires: tuple = ()
    files: tuple = ()
    kind: str = 'command'
    cwd: str = '.'
    depends: tuple = ()
    artifact: str = ''
    committed_source: bool = False


CHECKS = []


def add(name, group, argv, **kw):
    CHECKS.append(Check(name, group, tuple(argv), **kw))


add('fmt', 'ordinary', ['cargo', 'fmt', '--all', '--', '--check'], requires=('rustfmt',))
add('clippy', 'ordinary', ['cargo', 'clippy', '--workspace', '--all-targets', '--all-features', '--locked', '--', '-D', 'warnings'], timeout=1800, requires=('go', 'clippy'))
for suffix, features in [('default', []), ('all-features', ['--all-features'])]:
    add('workspace-' + suffix, 'ordinary', ['cargo', 'test', '--workspace', *features, '--locked'], timeout=1800, requires=('go',), kind='rust')
add('production-check', 'ordinary', ['cargo', 'check', '-p', 'rustsimhub-core', '--no-default-features', '--locked'], timeout=1800)
for name, files in [
    ('rootfs-syntax', ['tools/rootfs/scripts/build-rootfs.sh']),
    ('recovery-probe-syntax', ['tools/recovery-fastboot-probe.sh']),
    ('committed-build-syntax', ['tools/wsl-build-committed.sh']),
    ('recovery-syntax', ['tools/recovery/watch-edl-capture.sh']),
    ('field-syntax', ['tools/field/rsh-readonly-snapshot.sh']),
]:
    add(name, 'ordinary', ['sh', '-n', *files], files=tuple(files))
for name, directory, pattern in [('rootfs', 'tools/rootfs/scripts', 'test_rootfs.py'),
                                  ('recovery', 'tools/recovery', 'test_*.py'),
                                  ('field', 'tools/field', 'test_*.py')]:
    add(name, 'ordinary', ['python3', '-m', 'unittest', 'discover', '-s', directory, '-p', pattern], kind='unittest', files=(directory,))
add('offline-delivery', 'ordinary', ['python3', '-m', 'unittest', 'tools.offline_delivery.test_delivery', '-v'], kind='unittest', files=('tools/offline_delivery/test_delivery.py',))
add('kernel-artifact-audit', 'ordinary', ['python3', '-m', 'unittest', 'discover', '-s', 'tools/kernel-artifact-audit', '-p', 'test*.py'], kind='unittest', files=('tools/kernel-artifact-audit',))
add('source-privacy-audit', 'ordinary', ['python3', 'tools/audit-source.py', '--revision', 'HEAD'], files=('tools/audit-source.py',))

add('release-fixtures', 'ordinary', ['python3', 'tools/release/test_release.py',
    'SignatureTests', 'ReleaseTests', 'BackupTests', 'ContentTests'],
    files=('tools/release/test_release.py',), requires=('openssl',), kind='unittest')

# Only these reviewed Go stages receive fixed environment overrides. This is
# not a generic environment field, CLI assignment, or external command manifest.
NAS_PACKAGES = ('./control', './cmd/control')
NAS_COMMANDS = {
    'nas-control-test': ('go', '-C', 'tools/nas-adapter', 'test', '-race', '-count=1', '-timeout=60s', '-json', *NAS_PACKAGES),
    'nas-control-vet': ('go', '-C', 'tools/nas-adapter', 'vet', *NAS_PACKAGES),
}
NAS_ENV = (('GO111MODULE', 'on'), ('GOWORK', 'off'), ('GOTOOLCHAIN', 'local'), ('GOPROXY', 'off'), ('GOSUMDB', 'off'))


NKN_ENGINE_PACKAGES = ('./usagetx', './managed', './rootguard', './protocol', './bridge')
NKN_COMMANDS = {
    'nkn-engine-policy-test': ('go', '-C', 'tools/nkn-engine', 'test',
                               '-race', '-count=1', '-timeout=60s', '-v', *NKN_ENGINE_PACKAGES),
    'nkn-engine-policy-vet': ('go', '-C', 'tools/nkn-engine', 'vet', *NKN_ENGINE_PACKAGES),
    'nkn-checkin-vet': ('go', '-C', 'tools/nkn-usage-checkin', 'vet', '-mod=readonly', './...'),
    'nkn-checkin-test': ('go', '-C', 'tools/nkn-usage-checkin', 'test',
                         '-mod=readonly', '-race', '-count=1', '-timeout=60s', '-v', './...'),
}
OFFLINE_GO_COMMANDS = {**NAS_COMMANDS, **NKN_COMMANDS}


def fixed_environment(check):
    argv = OFFLINE_GO_COMMANDS.get(check.name)
    if argv is None:
        return {}
    if check.argv != argv or check.cwd != '.':
        raise ValueError('fixed Go environment requires its exact reviewed command')
    return dict(NAS_ENV)


for name, argv in NAS_COMMANDS.items():
    add(name, 'ordinary', argv, kind='go-json' if name.endswith('test') else 'command',
        requires=('go', 'go-race') if name.endswith('test') else ('go',),
        files=('tools/nas-adapter/control', 'tools/nas-adapter/cmd/control'), timeout=240)
for name, argv in NKN_COMMANDS.items():
    test = name.endswith('test')
    add(name, 'ordinary', argv, kind='go' if test else 'command',
        requires=('go', 'go-race') if test else ('go',),
        files=(argv[2] + '/go.mod',), timeout=240)

for name, script, kind in [
    ('arm-manifest', 'tools/test-arm-build-manifest.py', 'unittest'),
    ('pon-review', 'tools/test-pon-dump-review.py', 'command'),
    ('development-packager', 'tools/test-development-application-packager.py', 'command'),
    ('ap-package', 'tools/test-setup-ap-package.py', 'unittest'),
    ('ap-install', 'tools/test-setup-ap-install.py', 'unittest'),
]:
    requires = ('pycrypto', 'openssl') if name in ('development-packager', 'ap-package', 'ap-install') else ()
    add(name, 'ordinary', ['python3', script], files=(script,), kind=kind, requires=requires)
add('arm-manifest-optimized', 'ordinary', ['python3', '-O', 'tools/test-arm-build-manifest.py'], files=('tools/test-arm-build-manifest.py',), kind='unittest')
# Explicit synthetic Node scripts only. Browser-only and fixed-log entry points
# stay separate, as does the other project's scoped AirSIM job.
WEB = (
    'ap-wifi', 'call-test', 'clients', 'configuration-state', 'daily-phone', 'phone-regressions-292',
    'daily-sms', 'deadlines', 'diagnostics', 'event-sync', 'forwarding-history',
    'forwarding', 'incoming-call-test', 'indicator', 'media', 'nas-bridge',
    'network', 'nkn-status', 'operation-receipt', 'password', 'proof',
    'session', 'setup', 'sms-management',
    'test-center-component', 'test-center', 'usage-stats', 'wifi',
    'ap-scan-fence', 'app-imports', 'auto-update', 'bluetooth-mode', 'console-fencing',
    'console', 'device-badge', 'device-health', 'feature-finder', 'history',
    'network-policy', 'pr293-regressions', 'process-filters', 'sip-phones',
    'update-package', 'usb-share', 'wifi-profiles', 'workspace-events', 'workspace-state',
)
for name in WEB:
    script = 'tools/test-web-' + name + '.mjs'
    add('web-' + name, 'ordinary', ['node', script], files=(script,))
for name in ('usage-participation', 'nkn-product'):
    script = 'tools/test-web-' + name + '.mjs'
    add('web-' + name, 'ordinary', ['node', script], files=(script,))
add('usage-owner-rpc', 'ordinary', ['cargo', 'test', '-p', 'rustsimhub-core',
    '--features', 'product-providers-candidate', '--locked', '--offline',
    'nkn_product::tests::participation_'], kind='rust', timeout=600)
for name in ('cancel', 'controller', 'gatt-framing', 'static-update'):
    script = 'configurator/tests/' + name + '.mjs'
    add('configurator-' + name, 'ordinary', ['node', script], files=(script,))
add('go-offline-tests', 'ordinary', ['go', 'test', '-mod=readonly', '-count=1', '-timeout=120s', '-v', './...'], cwd='tools/nkn-engine', kind='go', timeout=240)
for name, action in [('native-test', 'test'), ('native-clippy', 'clippy')]:
    argv = ['cargo', action, '--manifest-path', 'native/audio-alsa/Cargo.toml']
    if action == 'clippy':
        argv += ['--all-targets']
    argv += ['--locked']
    if action == 'clippy':
        argv += ['--', '-D', 'warnings']
    add(name, 'native-audio', argv, requires=('audio',), kind='rust' if action == 'test' else 'command', timeout=1800)
    # Optional ordinary native tests, not the test=false private TURN drivers.
    optional = [*argv[:2], '--features', 'turn-relay', *argv[2:]]
    add(name + '-relay', 'native-audio', optional, requires=('audio',), kind='rust' if action == 'test' else 'command', timeout=1800)
add('compatibility-build', 'ordinary', ['cargo', 'build', '-p', 'rustsimhub-core', '-p', 'rustsimhub-forwarder', '-p', 'rustsimhub-core-launcher', '--no-default-features', '--locked'], committed_source=True, timeout=1800)
add('upgrade-compatibility', 'ordinary', ['python3', 'tools/test-upgrade-compatibility.py', '--launcher', 'target/debug/rustsimhub-core-launcher', '--core', 'target/debug/rustsimhub-core', '--worker', 'target/debug/rustsimhub-forwarder'], depends=('compatibility-build',))
add('worker-inspection', 'ordinary', ['python3', 'tools/test-forwarding-inspection.py', '--worker', 'target/debug/rustsimhub-forwarder'], depends=('compatibility-build',))
add('runner-unit', 'runner', ['python3', '-m', 'unittest', 'discover', '-s', 'tools/mainline-checks', '-p', 'test_*.py'], kind='unittest')
add('offline-b-source-inputs', 'ordinary',
    ['python3', '-m', 'unittest', 'discover', '-s', 'tools/product-integration', '-p', 'test_*.py', '-v'],
    kind='unittest', files=('tools/product-integration',))
# Specialized groups are opt-in. Use the original fixtures and privilege prefixes.
add('board-fixtures', 'root', ['sudo', '-n', 'python3', '-m', 'unittest', 'discover', '-s', 'tools/system', '-p', 'test_*.py'], requires=('root', 'mount'), kind='unittest', timeout=600)
add('ap-units', 'root', ['sudo', '-n', 'python3', 'tools/test-setup-ap-units.py'], requires=('root',), kind='command')
add('ap-build', 'root', ['cargo', 'build', '-p', 'rustsimhub-core', '-p', 'rustsimhub-edge', '-p', 'rustsimhub-setup-ap', '-p', 'rustsimhub-core-launcher', '--locked'], requires=('root',), timeout=1800)
AP = ('--core', 'target/debug/rustsimhub-core', '--edge', 'target/debug/rustsimhub-edge', '--ap', 'target/debug/rustsimhub-setup-ap')
add('ap-material', 'root', ['sudo', '-n', 'python3', 'tools/test-setup-ap-material.py', *AP, '--edge-user', '{user}'], requires=('root',), depends=('ap-build',))
add('core-launcher', 'root', ['sudo', '-n', 'python3', 'tools/test-core-launcher.py', '--launcher', 'target/debug/rustsimhub-core-launcher'], requires=('root',), depends=('ap-build',))
add('ap-chroot', 'root', ['sudo', '-n', 'python3', 'tools/test-setup-ap-install-chroot.py', *AP, '--launcher', 'target/debug/rustsimhub-core-launcher'], requires=('root',), depends=('ap-build',))
add('forwarder-artifacts', 'root-netns', ['cargo', 'test', '-p', 'rustsimhub-forwarder', '--lib', '--all-features', '--locked', '--no-run', '--message-format=json'], requires=('root', 'netns', 'mount'), artifact='forwarder-artifacts.json', timeout=1800)
add('storage-full', 'root-netns', ['sudo', '-n', 'python3', 'tools/test-forwarding-storage-full.py', '--cargo-artifacts', '{run}/forwarder-artifacts.json'], requires=('root', 'netns', 'mount'), depends=('forwarder-artifacts',))
add('update-build', 'root-netns', ['cargo', 'build', '-p', 'rustsimhub-update', '--locked'], requires=('root', 'netns'), timeout=1800)
add('update-artifacts', 'root-netns', ['cargo', 'test', '-p', 'rustsimhub-update', '--lib', '--all-features', '--locked', '--no-run', '--message-format=json'], requires=('root', 'netns'), artifact='update-artifacts.json', timeout=1800)
for name, script, args, deps in [
    ('update-state', 'test-update-state-inspection.py', ['--updater', 'target/debug/rustsimhub-update'], ['update-build']),
    ('metadata', 'test-metadata-process.py', ['--cargo-artifacts', '{run}/update-artifacts.json'], ['update-artifacts']),
    ('metadata-no-kill', 'test-metadata-process.py', ['--cargo-artifacts', '{run}/update-artifacts.json', '--missing-kill'], ['update-artifacts']),
    ('maintenance', 'test-maintenance-observation.py', ['--updater', 'target/debug/rustsimhub-update'], ['update-build']),
    ('signed-formats', 'test-signed-application-formats.py', ['--updater', 'target/debug/rustsimhub-update'], ['update-build']),
]:
    prefix = ['sudo', '-n', 'unshare', '--net']
    if name.startswith('metadata'):
        prefix += ['setpriv'] + (['--bounding-set=-kill'] if name == 'metadata-no-kill' else []) + ['--no-new-privs']
    add(name, 'root-netns', [*prefix, 'python3', 'tools/' + script, *args], requires=('root', 'netns'), depends=tuple(deps))
add('release-updater-fixtures', 'root-netns', ['sudo', '-n', 'unshare', '--net',
    'env', 'RSH_TEST_UPDATER=target/debug/rustsimhub-update',
    'python3', '-B', 'tools/release/test_release.py'],
    files=('tools/release/test_release.py',), requires=('root', 'netns', 'openssl'),
    kind='unittest', depends=('update-build',))
add('ipc-core-build', 'root-netns', ['cargo', 'build', '-p', 'rustsimhub-core', '--features', 'dev-fixtures', '--locked'], requires=('root', 'netns'), timeout=1800)
add('worker-build', 'root-netns', ['cargo', 'build', '-p', 'rustsimhub-forwarder', '--locked'], requires=('root', 'netns'), timeout=1800)
WORKER = ('--core', 'target/debug/rustsimhub-core', '--worker', 'target/debug/rustsimhub-forwarder')
add('worker-ipc', 'root-netns', ['sudo', '-n', 'python3', 'tools/test-forwarding-worker-ipc.py', '--core', 'target/debug/rustsimhub-core'], requires=('root', 'netns'), depends=('ipc-core-build',))
add('worker-process', 'root-netns', ['sudo', '-n', 'unshare', '--net', 'python3', 'tools/test-forwarding-worker-process.py', *WORKER], requires=('root', 'netns'), depends=('ipc-core-build', 'worker-build'))
add('indicator-build', 'root-systemd', ['cargo', 'build', '-p', 'rustsimhub-update', '--example', 'indicator-resource', '--locked'], requires=('root', 'systemd', 'mount'), timeout=1800)
add('indicator-stage', 'root-systemd', ['install', '-s', '-m', '0555', 'target/debug/examples/indicator-resource', '{run}/indicator-resource'], requires=('root', 'systemd', 'mount'), depends=('indicator-build',))
add('indicator-resource', 'root-systemd', ['sudo', '-n', 'python3', 'tools/test-update-indicator-resource.py', '--fixture', '{run}/indicator-resource'], requires=('root', 'systemd', 'mount'), depends=('indicator-stage',))
add('supervisor-core-build', 'root-systemd', ['cargo', 'build', '-p', 'rustsimhub-core', '--features', 'dev-fixtures', '--locked'], requires=('root', 'systemd', 'netns'), timeout=1800)
add('supervisor-worker-build', 'root-systemd', ['cargo', 'build', '-p', 'rustsimhub-forwarder', '--features', 'dev-fixtures', '--locked'], requires=('root', 'systemd', 'netns'), timeout=1800)
for name, args in [('unmanaged', []), ('managed', ['--managed']), *[(p, ['--managed', '--close-at', p]) for p in ('dns', 'tls', 'http', 'late_ack')]]:
    add('supervisor-' + name, 'root-systemd', ['sudo', '-n', 'unshare', '--net', 'python3', 'tools/test-forwarding-supervisor.py', *WORKER, *args], requires=('root', 'systemd', 'netns', 'polkit') if name != 'unmanaged' else ('root', 'systemd', 'netns'), depends=('supervisor-core-build', 'supervisor-worker-build'), timeout=300)

GROUPS = ('ordinary', 'native-audio', 'root', 'root-netns', 'root-systemd', 'runner')

# This is an inventory boundary, never an executable substitute for real browser evidence.
EXCLUSIONS = ({'name': 'web-recovery-session', 'status': 'not_run',
               'entrypoint': 'tools/run-web-recovery-session.py',
               'reason': 'browser-only WASM/WebCrypto/IndexedDB interop; needs prepared native peer/WASM and actual Chromium; not a Node script or real GATT acceptance'},)
