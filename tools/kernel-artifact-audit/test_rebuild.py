# SPDX-License-Identifier: AGPL-3.0-only
"""Synthetic checks for the public batch checker, no actual build inputs."""
from pathlib import Path
import tempfile
import unittest

from check_rebuild import Directory, Invalid, check_board, check_inventory, check_report, dependencies
from test_audit import dtb


class PublicBatchTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.path = self.root/'packaged-modules/drivers/a.ko'
        self.path.parent.mkdir(parents=True)
        self.path.write_bytes(b'fixture')
        self.path.chmod(0o644)

    def test_stock_mode_and_no_alias(self):
        name = 'packaged-modules/drivers/a.ko'
        with Directory(self.root) as src:
            self.assertEqual(src.read(name, 16, expected_mode=0o644), b'fixture')
            self.path.chmod(0o666)
            with self.assertRaisesRegex(Invalid, 'file_mode'):
                src.read(name, 16, expected_mode=0o644)
            self.path.with_suffix('.extra').hardlink_to(self.path)
            with self.assertRaisesRegex(Invalid, 'regular_single_link'):
                src.read(name, 16)

    def test_unknown_and_missing_module(self):
        with Directory(self.root) as src:
            check_inventory(src, {'drivers/a.ko'})
            with self.assertRaisesRegex(Invalid, 'unexpected_module'):
                check_inventory(src, {'drivers/b.ko'})
            with self.assertRaisesRegex(Invalid, 'module_inventory'):
                check_inventory(src, {'drivers/a.ko', 'drivers/b.ko'})

    def test_redirected_module_tree(self):
        self.path.parent.rename(self.root/'other')
        self.path.parent.symlink_to(self.root/'other')
        with Directory(self.root) as src, self.assertRaisesRegex(Invalid, 'module_directory'):
            check_inventory(src, {'drivers/a.ko'})

    def test_dependency_coverage(self):
        names = {'a', 'b'}
        self.assertEqual(dependencies(b'a: b\nb:\n', names), {'a': {'b'}, 'b': set()})
        for data in (b'a:', b'a: b\na:', b'a: c\nb:', b'a: a\nb:', b'a: b b\nb:'):
            with self.subTest(data=data), self.assertRaisesRegex(Invalid, 'dependency_'):
                dependencies(data, names)

    def test_board_swap(self):
        value = dtb(['thwc,ufi001c', 'qcom,msm8916'])
        check_board(value, 'ufi001c')
        with self.assertRaisesRegex(Invalid, 'wrong_board'):
            check_board(value, 'ufi003')

    def test_context_and_count(self):
        profile = dict(source_commit='a', source_tree='b', kernel_release='r', stock_module_count=681)
        report = dict(profile, kind='independent-fixed-base-kernel-rebuild', passed=True,
                      source_unchanged=True, image_byte_identical=True, compressed_kernel_byte_identical=True,
                      packaged_modules_byte_identical=True, packaged_module_count=681)
        check_report(report, profile, 681)
        for change in (dict(source_tree='mixed'), dict(passed=1), dict(packaged_module_count=680)):
            with self.subTest(change=change), self.assertRaisesRegex(Invalid, 'build_context'):
                check_report({**report, **change}, profile, 681)


if __name__ == '__main__':
    unittest.main()
