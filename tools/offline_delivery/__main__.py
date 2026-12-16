# SPDX-License-Identifier: AGPL-3.0-only
import argparse
import contextlib
import sys
import subprocess
from . import evidence, initramfs, relay, rootfs
from .common import Directory, Invalid, canonical, parse, need, audit


def main():
    parser = argparse.ArgumentParser(description='C25/27/29/30 offline candidates; default prints a no-read plan')
    parser.add_argument('operation', choices=('rootfs', 'compare-rootfs', 'initramfs', 'evidence', 'relay', 'check-relay'))
    parser.add_argument('--manifest')
    parser.add_argument('--inputs')
    parser.add_argument('--output')
    parser.add_argument('--other')
    parser.add_argument('--kernel-manifest')
    parser.add_argument('--kernel-inputs')
    parser.add_argument('--run', action='store_true')
    args = parser.parse_args()
    if not args.run:
        print(canonical({'operation': args.operation, 'plan_only': True, 'reads_performed': False, 'authorization_verified': False}).decode(), end='')
        return 0
    with contextlib.ExitStack() as stack:
        def directory(path):
            need(isinstance(path, str) and bool(path), 'missing_directory')
            return stack.enter_context(Directory(path))
        def manifest(path):
            from pathlib import Path
            need(isinstance(path, str) and bool(path), 'missing_manifest')
            p = Path(path)
            obj = parse(directory(str(p.parent)).read(p.name, 256 * 1024))
            need(type(obj) is dict, 'manifest_object')
            return obj
        if args.operation != 'initramfs':
            need(args.kernel_manifest is None and args.kernel_inputs is None, 'unexpected_kernel_args')
        if args.operation == 'compare-rootfs':
            result = rootfs.compare(directory(args.inputs), directory(args.other))
        elif args.operation == 'check-relay':
            result = relay.validate(manifest(args.manifest), directory(args.inputs))
        elif args.operation == 'evidence':
            result = evidence.validate(manifest(args.manifest))
        else:
            need(isinstance(args.output, str) and bool(args.output), 'missing_output')
            m = manifest(args.manifest)
            if args.operation == 'rootfs':
                result = rootfs.compose(m, directory(args.inputs), args.output)
            elif args.operation == 'initramfs':
                has_km = args.kernel_manifest is not None
                has_kd = args.kernel_inputs is not None
                need(has_km == has_kd, 'kernel_pair')
                if has_km:
                    km = manifest(args.kernel_manifest)
                    need(isinstance(args.kernel_inputs, str) and bool(args.kernel_inputs), 'missing_directory')
                    kd = stack.enter_context(audit.Directory(args.kernel_inputs))
                else:
                    km, kd = None, None
                result = initramfs.compose(m, directory(args.inputs), args.output, km, kd)
            else:
                result = relay.compose(m, args.output)
        # Reports contain only finite metadata, never input contents/errors.
        print(canonical(result).decode(), end='')
    return 0


if __name__ == '__main__':
    try:
        raise SystemExit(main())
    except (Invalid, audit.Missing, OSError, ValueError, KeyError, TypeError, RecursionError, TimeoutError, subprocess.SubprocessError):
        print('offline_delivery: rejected input or incomplete output', file=sys.stderr)
        raise SystemExit(2)
