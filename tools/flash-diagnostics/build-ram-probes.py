#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Reproduce the UFI001C RAM diagnostics from pinned, board-generic inputs."""

import argparse
import gzip
import hashlib
from pathlib import Path
import struct

PAGE_SIZE = 2048
DTB_HASH = "f4df04ccb5f6b670b5b9349ff0771676a4e74f26ada133ad7c63c82a68616a57"
LK2ND_HASH = "8f5f788b45b96447517ff121f20841e6bfc95a5d7c4b48fdedb855d90f593144"
RESET_HASHES = {
    2: "cd343b9bd2dbd643be4eb72d930b578c595aa0bad7c2a188f3a07b397fb00025",
    5: "47220d88e9a15dff63ec923f0e6009bbf4e993ed59c1ceef025dec7e1770c7bf",
    30: "27c9ece2917886e99e1bd6a54b0802fe6a04b4de9a35fdacc0f165c4d09f9d22",
}
BRIDGE_HASH = "d58921ea9ad6b6a168e92de36126c7ff6255b061704ef2b7e47ba5b2db71ea05"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def load_dtb(path):
    data = path.read_bytes()
    # Match the one approved static tree, even if supplied inside the 131 boot image.
    marker = struct.pack(">II", 0xD00DFEED, 52146)
    start = data.find(marker)
    while start >= 0:
        dtb = data[start : start + 52146]
        if sha256(dtb) == DTB_HASH:
            return dtb
        start = data.find(marker, start + len(marker))
    raise ValueError("input has no matching static UFI001C 131 DTB")


def pad(data, alignment=PAGE_SIZE):
    return data + bytes(-len(data) % alignment)


def pack(header, kernel, ramdisk=b""):
    header = bytearray(header)
    struct.pack_into("<I", header, 8, len(kernel))
    struct.pack_into("<I", header, 16, len(ramdisk))
    struct.pack_into("<I", header, 40, 0)
    boot_id = hashlib.sha1()
    for segment in (kernel, ramdisk, b""):
        boot_id.update(segment)
        boot_id.update(struct.pack("<I", len(segment)))
    header[576:608] = boot_id.digest().ljust(32, b"\0")
    return bytes(header) + pad(kernel) + pad(ramdisk)


def reset_image(raw, dtb):
    if len(raw) != 140 or raw[56:60] != b"ARM\x64":
        raise ValueError("expected the 140-byte ARM64 PSCI reset payload")
    header = bytearray(PAGE_SIZE)
    # Legacy Android boot header addresses used by the verified UFI001C image.
    struct.pack_into("<8s10I", header, 0, b"ANDROID!", 0, 0x80080000,
                     0, 0x82000000, 0, 0x80F00000, 0x81E00000, PAGE_SIZE, 0, 0)
    compressed = bytearray(gzip.compress(raw, mtime=0))
    # Normalize the gzip OS field across Python/zlib versions.
    compressed[9] = 255
    return pack(header, bytes(compressed) + dtb)


def bridge_image(path, dtb):
    source = path.read_bytes()
    if sha256(source) != LK2ND_HASH:
        raise ValueError("expected the upstream LK2nd 23.1 MSM8916 image")
    kernel_size, _, ramdisk_size, _, second_size, _, _, page_size, _, version = (
        struct.unpack_from("<10I", source, 8)
    )
    if source[:8] != b"ANDROID!" or page_size != PAGE_SIZE or second_size or version:
        raise ValueError("unexpected LK2nd Android boot header")
    kernel = bytearray(pad(source[PAGE_SIZE : PAGE_SIZE + kernel_size], 8))
    if kernel[36:40] != bytes.fromhex("18286f01"):
        raise ValueError("expected an ARM zImage")
    struct.pack_into("<I", kernel, 44, len(kernel))
    ramdisk_start = PAGE_SIZE + (kernel_size + PAGE_SIZE - 1) // PAGE_SIZE * PAGE_SIZE
    ramdisk = source[ramdisk_start : ramdisk_start + ramdisk_size]
    return pack(source[:PAGE_SIZE], bytes(kernel) + dtb, ramdisk)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dtb-or-boot", required=True, type=Path)
    parser.add_argument("--lk2nd", type=Path, help="original upstream 23.1 image")
    parser.add_argument("--output", required=True, type=Path, help="new output directory")
    args = parser.parse_args()

    try:
        dtb = load_dtb(args.dtb_or_boot)
        artifacts = Path(__file__).resolve().parent / "artifacts"
        outputs = {}
        for seconds, expected in RESET_HASHES.items():
            name = f"arm64-reset-{seconds}s"
            raw = (artifacts / f"{name}.Image").read_bytes()
            outputs[f"{name}.img"] = (reset_image(raw, dtb), expected)
        if args.lk2nd:
            outputs["lk2nd-23.1-ufi001c-ram.img"] = (bridge_image(args.lk2nd, dtb), BRIDGE_HASH)
        for name, (image, expected) in outputs.items():
            if sha256(image) != expected:
                raise ValueError(f"{name}: output differs from the lab reference")
        try:
            args.output.mkdir()
        except FileExistsError as error:
            raise ValueError("output directory already exists") from error
        for name, (image, expected) in outputs.items():
            (args.output / name).write_bytes(image)
            print(f"{expected}  {name}")
    except (OSError, ValueError, struct.error) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
