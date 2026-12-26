# SPDX-License-Identifier: AGPL-3.0-only
"""Shared contract for A/B composition, image verification and the web installer."""
from pathlib import Path
import stat

PROFILE = Path(__file__).resolve().parents[2] / "firmware/system/update-health"
HEADLESS = Path("etc/systemd/system.conf.d/85-rustsimhub-headless.conf")
STORAGE = "rustsimhub-ab-storage.service"
MOUNT = r"opt-rustsimhub-web\x2dupdate.mount"
ORDER = {
    STORAGE + ".d/91-early.conf": "ab-storage-order.conf",
    MOUNT + ".d/91-early.conf": "web-spool-order.conf",
}


def verify_headless(tree):
    """Do not accept a missing, linked or overridden manager template."""
    path = tree / HEADLESS
    if (any(parent.is_symlink() for parent in path.parents if parent != tree)
            or path.is_symlink() or not path.is_file()):
        raise ValueError("Missing or linked headless manager configuration")
    info = path.stat()
    if (stat.S_IMODE(info.st_mode) != 0o644 or info.st_nlink != 1
            or info.st_uid != 0 or info.st_gid != 0
            or path.read_bytes() != b"[Manager]\nShowStatus=no\n"):
        raise ValueError("Unexpected headless manager configuration")


def verify_order(tree):
    """Check real files before creating either slot. A report flag alone is insufficient."""
    for relative, source in ORDER.items():
        path = tree / "etc/systemd/system" / relative
        if (any(parent.is_symlink() for parent in path.parents if parent != tree)
                or path.is_symlink() or not path.is_file()):
            raise ValueError(f"Missing or linked A/B storage dependency: {relative}")
        info = path.stat()
        if (stat.S_IMODE(info.st_mode) != 0o644 or info.st_nlink != 1
                or info.st_uid != 0 or info.st_gid != 0
                or path.read_bytes() != (PROFILE / source).read_bytes()):
            raise ValueError(f"Unexpected A/B storage dependency: {relative}")
