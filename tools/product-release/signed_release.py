#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Build, sign (offline key), and verify RustSimHub RSHAPP01 signed releases.

Supports both board targets: ``ufi003-v02`` and ``ufi001c`` (arch: ``aarch64``),
reusing the exact wire format of ``crates/update/src/bundle.rs``:
``b"RSHAPP01" + be32(manifest_len) + manifest + ed25519_sig(64) + payloads``
with signing domain ``b"RustSimHub.AppManifest.v1\\0" + manifest``.

Uses only the Python standard library (including a self-contained RFC 8032
Ed25519 implementation for offline test-key verification when ``cryptography``
is not installed). Never use ephemeral test keys for production releases.
"""
from __future__ import annotations

import hashlib
import json
import struct
from pathlib import Path
from typing import Iterable

MAGIC = b"RSHAPP01"
DOMAIN = b"RustSimHub.AppManifest.v1\x00"
MAX_MANIFEST = 8192
MAX_PAYLOAD = 24 * 1024 * 1024
SUPPORTED_BOARDS = ("ufi003-v02", "ufi001c")
TARGET_ARCH = "aarch64"

FILES_V1 = (
    "rustsimhub-core",
    "simhubctl",
    "rustsimhub-edge",
    "rustsimhub-audio-alsa",
    "Opus-COPYING.txt",
)
FILES_V2 = (
    "rustsimhub-core",
    "simhubctl",
    "rustsimhub-edge",
    "rustsimhub-audio-alsa",
    "rustsimhub-forwarder",
    "Opus-COPYING.txt",
)

# --- Minimal RFC 8032 Ed25519 (stdlib only) ---
_B = 256
_Q = 2**255 - 19
_L = 2**252 + 27742317777372353535851937790883648493
_D = -121665 * pow(121666, _Q - 2, _Q) % _Q
_I = pow(2, (_Q - 1) // 4, _Q)


def _ed_xrecover(y: int) -> int:
    xx = (y * y - 1) * pow(_D * y * y + 1, _Q - 2, _Q) % _Q
    x = pow(xx, (_Q + 3) // 8, _Q)
    if (x * x - xx) % _Q != 0:
        x = (x * _I) % _Q
    if x % 2 != 0:
        x = _Q - x
    return x


_BY = 4 * pow(5, _Q - 2, _Q) % _Q
_BX = _ed_xrecover(_BY)
_BASE = (_BX % _Q, _BY % _Q)


def _ed_add(p: tuple[int, int], q: tuple[int, int]) -> tuple[int, int]:
    x1, y1 = p
    x2, y2 = q
    t = _D * x1 * x2 * y1 * y2 % _Q
    x3 = (x1 * y2 + x2 * y1) * pow(1 + t, _Q - 2, _Q) % _Q
    y3 = (y1 * y2 + x1 * x2) * pow(1 - t, _Q - 2, _Q) % _Q
    return x3, y3


def _ed_scalarmult(p: tuple[int, int], e: int) -> tuple[int, int]:
    res = (0, 1)
    addend = p
    while e > 0:
        if e & 1:
            res = _ed_add(res, addend)
        addend = _ed_add(addend, addend)
        e >>= 1
    return res


def _ed_encodepoint(p: tuple[int, int]) -> bytes:
    x, y = p
    bits = y | ((x & 1) << 255)
    return bits.to_bytes(32, "little")


def _ed_decodepoint(s: bytes) -> tuple[int, int]:
    if len(s) != 32:
        raise ValueError("invalid Ed25519 point length")
    bits = int.from_bytes(s, "little")
    y = bits & ((1 << 255) - 1)
    x_sign = bits >> 255
    if y >= _Q:
        raise ValueError("invalid Ed25519 y coordinate")
    x = _ed_xrecover(y)
    if (x & 1) != x_sign:
        x = _Q - x
    return x, y


def ed25519_public_key(seed: bytes) -> bytes:
    if len(seed) != 32:
        raise ValueError("Ed25519 seed must be 32 bytes")
    h = hashlib.sha512(seed).digest()
    a = int.from_bytes(h[:32], "little")
    a &= (1 << 254) - 8
    a |= 1 << 254
    return _ed_encodepoint(_ed_scalarmult(_BASE, a))


def ed25519_sign(seed: bytes, msg: bytes) -> bytes:
    if len(seed) != 32:
        raise ValueError("Ed25519 seed must be 32 bytes")
    h = hashlib.sha512(seed).digest()
    a = int.from_bytes(h[:32], "little")
    a &= (1 << 254) - 8
    a |= 1 << 254
    pub = _ed_encodepoint(_ed_scalarmult(_BASE, a))
    r = int.from_bytes(hashlib.sha512(h[32:] + msg).digest(), "little") % _L
    r_enc = _ed_encodepoint(_ed_scalarmult(_BASE, r))
    k = int.from_bytes(hashlib.sha512(r_enc + pub + msg).digest(), "little") % _L
    s = (r + k * a) % _L
    return r_enc + s.to_bytes(32, "little")


def ed25519_verify(pub: bytes, msg: bytes, sig: bytes) -> bool:
    if len(pub) != 32 or len(sig) != 64:
        return False
    try:
        r_pt = _ed_decodepoint(sig[:32])
        a_pt = _ed_decodepoint(pub)
    except ValueError:
        return False
    s = int.from_bytes(sig[32:], "little")
    if s >= _L:
        return False
    k = int.from_bytes(hashlib.sha512(sig[:32] + pub + msg).digest(), "little") % _L
    lhs = _ed_scalarmult(_BASE, s)
    rhs = _ed_add(r_pt, _ed_scalarmult(a_pt, k))
    return lhs == rhs


class ReleaseError(ValueError):
    """Structured rejection reason matching crates/update::Error."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(f"{code}: {message}")
        self.code = code


def sha256_hex(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def expected_files(fmt: int) -> tuple[str, ...]:
    if fmt == 1:
        return FILES_V1
    if fmt == 2:
        return FILES_V2
    raise ReleaseError("invalid", f"unsupported manifest format {fmt}")


def build_manifest(
    *,
    board: str,
    epoch: int,
    schema_min: int,
    schema_max: int,
    source_sha256: str,
    payloads: dict[str, bytes],
    fmt: int = 2,
    development_fixtures: bool = False,
) -> bytes:
    if board not in SUPPORTED_BOARDS:
        raise ReleaseError("board", f"unsupported board {board!r}")
    if epoch <= 0:
        raise ReleaseError("invalid", "epoch must be positive")
    if schema_min <= 0 or schema_max < schema_min:
        raise ReleaseError("schema", "invalid schema range")
    names = expected_files(fmt)
    if set(payloads.keys()) != set(names):
        raise ReleaseError("invalid", f"payload set mismatch for format {fmt}")
    entries = []
    total = 0
    for name in names:
        blob = payloads[name]
        total += len(blob)
        entries.append({"name": name, "bytes": len(blob), "sha256": sha256_hex(blob)})
    if total > MAX_PAYLOAD:
        raise ReleaseError("invalid", "total payload exceeds MAX_PAYLOAD")
    doc = {
        "format": fmt,
        "kind": "application",
        "board": board,
        "arch": TARGET_ARCH,
        "epoch": epoch,
        "schema_min": schema_min,
        "schema_max": schema_max,
        "source_sha256": source_sha256,
        "development_fixtures": development_fixtures,
        "files": entries,
    }
    raw = json.dumps(doc, separators=(",", ":"), sort_keys=False).encode("utf-8")
    if len(raw) > MAX_MANIFEST:
        raise ReleaseError("invalid", "manifest exceeds MAX_MANIFEST")
    return raw


def pack_signed_bundle(manifest: bytes, seed: bytes, payloads: dict[str, bytes]) -> bytes:
    parsed = json.loads(manifest.decode("utf-8"))
    names = expected_files(parsed["format"])
    sig = ed25519_sign(seed, DOMAIN + manifest)
    out = bytearray()
    out.extend(MAGIC)
    out.extend(struct.pack(">I", len(manifest)))
    out.extend(manifest)
    out.extend(sig)
    for name in names:
        out.extend(payloads[name])
    return bytes(out)


def verify_signed_bundle(
    bundle: bytes,
    public_key: bytes,
    *,
    expected_board: str,
    device_schema: int,
    min_epoch: int,
) -> dict:
    if expected_board not in SUPPORTED_BOARDS:
        raise ReleaseError("board", f"unknown expected board {expected_board!r}")
    if not bundle.startswith(MAGIC):
        raise ReleaseError("invalid", "missing RSHAPP01 header")
    off = len(MAGIC)
    if len(bundle) < off + 4:
        raise ReleaseError("invalid", "truncated manifest length")
    manifest_len = struct.unpack(">I", bundle[off : off + 4])[0]
    off += 4
    if manifest_len == 0 or manifest_len > MAX_MANIFEST or len(bundle) < off + manifest_len + 64:
        raise ReleaseError("invalid", "invalid manifest length")
    manifest_bytes = bundle[off : off + manifest_len]
    off += manifest_len
    sig = bundle[off : off + 64]
    off += 64
    if not ed25519_verify(public_key, DOMAIN + manifest_bytes, sig):
        raise ReleaseError("signature", "Ed25519 signature verification failed")
    manifest = json.loads(manifest_bytes.decode("utf-8"))
    if manifest.get("board") != expected_board:
        raise ReleaseError("board", f"package board {manifest.get('board')!r} != {expected_board!r}")
    if manifest.get("arch") != TARGET_ARCH:
        raise ReleaseError("board", f"package arch {manifest.get('arch')!r} != {TARGET_ARCH!r}")
    if not (manifest["schema_min"] <= device_schema <= manifest["schema_max"]):
        raise ReleaseError("schema", f"device schema {device_schema} out of range")
    if manifest["epoch"] < min_epoch:
        raise ReleaseError("rollback", f"epoch {manifest['epoch']} < floor {min_epoch}")
    expected_files(manifest["format"])
    tail = bundle[off:]
    cursor = 0
    for entry in manifest["files"]:
        size = entry["bytes"]
        if cursor + size > len(tail):
            raise ReleaseError("integrity", f"truncated payload {entry['name']}")
        chunk = tail[cursor : cursor + size]
        cursor += size
        if sha256_hex(chunk) != entry["sha256"]:
            raise ReleaseError("integrity", f"sha256 mismatch for {entry['name']}")
    if cursor != len(tail):
        raise ReleaseError("integrity", "trailing unauthenticated bytes in bundle")
    return {
        "verified": True,
        "board": manifest["board"],
        "arch": manifest["arch"],
        "epoch": manifest["epoch"],
        "schema_min": manifest["schema_min"],
        "schema_max": manifest["schema_max"],
        "manifest_sha256": sha256_hex(manifest_bytes),
        "upgrade_order": ["nas", "sticks"],
        "rollback_supported": True,
    }


def write_release_metadata(out_dir: Path, artifacts: Iterable[tuple[str, bytes]], min_epoch: int) -> dict:
    out_dir.mkdir(parents=True, exist_ok=True)
    sums = []
    rows = []
    for name, data in artifacts:
        (out_dir / name).write_bytes(data)
        digest = sha256_hex(data)
        sums.append(f"{digest}  {name}")
        rows.append({"name": name, "bytes": len(data), "sha256": digest})
    (out_dir / "SHA256SUMS").write_text("\n".join(sums) + "\n", encoding="utf-8")
    compat = {
        "boards": list(SUPPORTED_BOARDS),
        "arch": TARGET_ARCH,
        "min_compatible_epoch": min_epoch,
        "upgrade_order": ["nas", "sticks"],
        "rollback_supported": True,
        "release_ready": False,
        "artifacts": rows,
    }
    (out_dir / "compatibility-manifest.json").write_text(
        json.dumps(compat, indent=2) + "\n", encoding="utf-8"
    )
    return compat
