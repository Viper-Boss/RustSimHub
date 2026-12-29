# SPDX-License-Identifier: AGPL-3.0-only
"""System tree traversal must work without weakening private base directories."""
import importlib.util
import json
import os
import pathlib
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

TOOLS = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
spec = importlib.util.spec_from_file_location('compose_tree', TOOLS / 'compose-system-tree.py')
compose = importlib.util.module_from_spec(spec)
spec.loader.exec_module(compose)


class CompositionPermissionsTests(unittest.TestCase):
    @unittest.skipUnless(hasattr(os, 'O_NOFOLLOW'), 'Linux artifact checks')
    def test_offline_inventory_has_no_extra_state_or_substitutions(self):
        from unittest.mock import patch
        profile = compose.offline_profile
        with tempfile.TemporaryDirectory() as directory:
            folder = pathlib.Path(directory)
            header = bytearray(64)
            header[:7] = b'\x7fELF\x02\x01\x01'
            header[16], header[18], header[52] = 2, 183, 64
            for name in profile.BINARIES:
                (folder / name).write_bytes(header)
            (folder / profile.NOTICE).write_bytes((profile.ROOT / 'licenses' / profile.NOTICE).read_bytes())
            build = dict(revision='a'*40, target='aarch64-unknown-linux-gnu', development_fixtures=False,
                         offline_only=True, database_schema=6, source_archive_sha256='b'*64,
                         artifact_sha256=profile.inventory(folder))
            manifest = folder / 'build.json'
            with patch.object(profile, 'verify_source'):
                def check(**updates):
                    manifest.write_text(json.dumps({**build, **updates}))
                    return profile.check(folder, build['revision'], folder / 'unused.tar')
                self.assertEqual(check(), build)
                for invalid in (dict(revision='c'*40), dict(offline_only=False), dict(owner='extra'),
                                dict(artifact_sha256={}), dict(development_fixtures=True)):
                    with self.assertRaises(ValueError):
                        check(**invalid)
                stray = folder / 'state.db'
                stray.touch()
                with self.assertRaises(ValueError):
                    check()
                stray.unlink()
                worker = folder / 'rustsimhub-audio-alsa'
                worker.write_bytes(header + b'changed')
                with self.assertRaises(ValueError):
                    check()
                worker.unlink()
                with self.assertRaises(ValueError):
                    check()
                worker.symlink_to(folder / 'rustsimhub-core')
                with self.assertRaises(OSError):
                    check()

    def test_statistics_unit_exposes_only_a_read_only_stop_flag(self):
        unit = (TOOLS / 'nkn-usage-checkin/rustsimhub-usage-checkin.service').read_bytes()
        compose.check_usage_isolation(unit)
        for bad in (unit.replace(b'!/var/lib/', b'/var/lib/'),
                    unit.replace(b'BindReadOnlyPaths=', b'BindPaths='),
                    unit.replace(b'usage-checkin-control:', b'usage-participation:'),
                    unit.replace(b'DynamicUser=yes', b'DynamicUser=no'),
                    unit + b'\nBindReadOnlyPaths=/var/lib/rustsimhub:/data\n'):
            with self.assertRaises(AssertionError):
                compose.check_usage_isolation(bad)

    def test_offline_profile_rejects_activation_before_opening_inputs(self):
        for option in ('--signed-application', '--firstboot-ap-artifacts', '--usage-checkin-artifacts',
                       '--native-artifacts', '--ab-boot-candidate', '--network-agent-artifacts'):
            result = subprocess.run([sys.executable, '-B', str(TOOLS / 'compose-system-tree.py'),
                                     '--base', '.', '--out', 'unused', '--artifacts', '.',
                                     '--offline-profile', 'unused.tar', option, '.'],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn('Offline profile is exclusive', result.stderr)

    def test_restrictive_umask_keeps_program_parents_and_metadata_readable(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary)
            previous = os.umask(0o077)
            try:
                compose.write_metadata(root, 'opt/rustsimhub/factory/source/build.json', {'source': 'synthetic'})
                compose.directory(compose.destination(root, 'opt/rustsimhub/selected'), 0o755)
                compose.directory(compose.destination(root, 'opt/rustsimhub/versions'), 0o700)
            finally:
                os.umask(previous)
            for name in ('opt', 'opt/rustsimhub', 'opt/rustsimhub/factory', 'opt/rustsimhub/factory/source', 'opt/rustsimhub/selected'):
                self.assertEqual(stat.S_IMODE((root / name).stat().st_mode), 0o755)
            self.assertEqual(stat.S_IMODE((root / 'opt/rustsimhub/versions').stat().st_mode), 0o700)
            metadata = root / 'opt/rustsimhub/factory/source/build.json'
            self.assertEqual(stat.S_IMODE(metadata.stat().st_mode), 0o644)
            self.assertEqual(json.loads(metadata.read_text()), {'source': 'synthetic'})

    def test_existing_private_parent_is_preserved_and_symlink_escape_refused(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary)
            (root / 'private').mkdir(mode=0o700)
            compose.destination(root, 'private/new/file')
            self.assertEqual(stat.S_IMODE((root / 'private').stat().st_mode), 0o700)
            (root / 'alias').symlink_to(root / 'private', target_is_directory=True)
            with self.assertRaises(AssertionError):
                compose.destination(root, 'alias/escape/file')
            with self.assertRaises(AssertionError):
                compose.destination(root, '../escape')
            (root / 'file').write_text('synthetic')
            with self.assertRaises(AssertionError):
                compose.destination(root, 'file/child')

    @unittest.skipUnless(hasattr(os, 'geteuid') and os.geteuid() == 0 and shutil.which('setpriv'), 'Linux root/setpriv needed for actual service UID traversal')
    def test_service_uid_can_execute_new_slot_under_restrictive_umask(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary)
            root.chmod(0o755)
            previous = os.umask(0o077)
            try:
                target = compose.destination(root, 'opt/rustsimhub/factory/source/program')
                target.write_text('#!/bin/sh\nprintf "synthetic-service-ok\\n"\n')
                target.chmod(0o555)
            finally:
                os.umask(previous)
            result = subprocess.run(['setpriv', '--reuid=986', '--regid=986', '--clear-groups', str(target)], capture_output=True, text=True, check=True)
            self.assertEqual(result.stdout, 'synthetic-service-ok\n')
