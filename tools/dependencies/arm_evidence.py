#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-only
"""Review local ARM build outputs against fixed locks, Debian packages and OSV snapshots."""
import argparse
import base64
from collections import defaultdict
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
from zipfile import ZipFile

from advisories import screen
from arm_inventory import ROOT, REPORT, build

# This is an inventory for a particular build, never a device admission decision.
PROGRAMS = ["public/" + name for name in ("rustsimhub-core", "rustsimhub-audio-alsa",
            "rustsimhub-edge", "rustsimhub-forwarder", "simhubctl")] + [
            "resident/shared/rustsimhub-usb-share", "resident/ufi001c/rustsimhub-update",
            "resident/ufi003-v02/rustsimhub-update"]
LIBS = {"libgcc_s.so.1": ("libgcc-s1", "gcc-14-base"),
        "libasound.so.2": ("libasound2t64", "libasound2t64"),
        **{n: ("libc6", "libc6") for n in ("libc.so.6", "libm.so.6", "ld-linux-aarch64.so.1")}}
REPLACED = {"github.com/gorilla/websocket": "./source/gorilla-websocket",
            "github.com/nknorg/ncp-go": "./source/third_party/ncp-go",
            "github.com/nknorg/nkn-sdk-go": "./source/third_party/nkn-sdk-go"}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def checked(file, expected):
    raw = file.read_bytes()
    require(sha(raw) == expected, "locked input changed: " + file.name)
    return raw


def notice(name):
    return Path(name).name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "PATENTS"))


def rust_notices(rows, cache, upstream):
    locks = json.loads((ROOT / "docs/dependencies/rust-license-sources.json").read_bytes())
    result = {}
    for name, ver, _, checksum in rows:
        if checksum == "workspace":
            continue
        ident = name + "-" + ver
        data = checked(cache / (ident + ".crate"), checksum)
        texts = {}
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as src:
            for item in src:
                if not item.isfile():
                    continue
                key = item.name.removeprefix(ident + "/")
                if notice(key) or key.startswith("LICENSES/"):
                    texts[key] = sha(src.extractfile(item).read())
                elif name == "bech32" and key == "src/lib.rs":
                    source = src.extractfile(item).read()
                    require(b"Permission is hereby granted" in source, "missing inline MIT notice")
                    texts[key] = sha(source)
            if not texts:
                lock = locks.pop(ident)
                vcs = json.load(src.extractfile(ident + "/.cargo_vcs_info.json"))
                require(vcs["git"]["sha1"] == lock["revision"], "upstream revision mismatch")
                for key, digest in lock["files"].items():
                    require(re.fullmatch(r"(?:LICENSES/)?[A-Za-z0-9_.-]+", key) and Path(key).name,
                            "unexpected upstream notice path")
                    checked(upstream/ident/key, digest)
                    texts["upstream/" + key] = digest
        result[ident] = texts
    require(not locks, "unused license pins")
    return result


def go_archive(path, prefix, expected):
    texts, manifest = {}, hashlib.sha256()
    with ZipFile(path) as src:
        names = src.namelist()
        require(len(names) == len(set(names)), "duplicate Go archive entry")
        for name in sorted(names):
            require(name.startswith(prefix + "/") and "\n" not in name, "Go module path")
            digest = sha(src.read(name))
            manifest.update(f"{digest}  {name}\n".encode())
            if notice(name):
                texts[name[len(prefix)+1:]] = digest
    require("h1:" + base64.b64encode(manifest.digest()).decode() == expected, "Go checksum")
    require(texts, "missing Go license: " + prefix)
    return texts


def native_packages(directory):
    lock = json.loads((ROOT / "firmware/base-system.lock.json").read_bytes())
    packages = {p["name"]: p for p in lock["packages"]["versions"]}
    result = {}
    for package in sorted({p for pair in LIBS.values() for p in pair}):
        pin = packages[package]
        raw = checked(directory / (package + ".deb"), pin["deb_sha256"])
        files = {}
        # Process the checked bytes, never run maintainer scripts or follow archive symlinks.
        with tempfile.NamedTemporaryFile() as package_file:
            package_file.write(raw)
            package_file.flush()
            data = subprocess.check_output(["dpkg-deb", "--fsys-tarfile", package_file.name])
        with tarfile.open(fileobj=io.BytesIO(data)) as src:
            for item in src:
                if item.isfile():
                    key = item.name.removeprefix("./")
                    if key == f"usr/share/doc/{package}/copyright" or (
                            key.startswith("usr/lib/aarch64-linux-gnu/") and
                            any(Path(key).name == n or Path(key).name.startswith(n + ".")
                                for n, pair in LIBS.items() if package == pair[0])):
                        files[key] = sha(src.extractfile(item).read())
        result[package] = {**pin, "files": files}
    for name, (package, docs) in LIBS.items():
        require(any(Path(f).name == name or Path(f).name.startswith(name + ".")
                    for f in result[package]["files"]), "missing library " + name)
        require(f"usr/share/doc/{docs}/copyright" in result[docs]["files"], "missing Debian license")
    return result


def read_binary(file):
    header = file.read_bytes()
    require(header[:6] == b"\x7fELF\x02\x01" and header[18:20] == b"\xb7\x00", "not ARM64 ELF")
    table = subprocess.check_output(["readelf", "-d", "-W", file], text=True, env={"LC_ALL": "C"})
    libs = sorted(re.findall(r"\(NEEDED\).*?\[([^\]]+)\]", table))
    require(len(libs) == table.count("(NEEDED)") and set(libs) <= LIBS.keys(), "untracked runtime")
    return dict(sha256=sha(header), needed=libs)


def go_binary(path, sums, managed):
    result = read_binary(path)
    lines = subprocess.check_output(["go", "version", "-m", path], text=True).splitlines()
    runtime = lines[0].rsplit(": go", 1)[1]
    require(runtime == ("1.27.3" if managed else "1.25.7"), "unexpected Go runtime")
    linked = {}
    for i, line in enumerate(lines):
        if line.startswith("\tdep\t"):
            _, name, ver, *value = line.split()
            require(name not in linked and (name, ver) in sums, "unexpected Go dependency")
            patched = managed and name in REPLACED
            if patched:
                require(not value and lines[i+1].split() == ["=>", REPLACED[name], "(devel)"],
                        "unexpected local replacement")
            else:
                require(value == [sums[name, ver]], "linked Go hash mismatch")
            linked[name] = dict(version=ver, locally_patched=patched)
    require(bool(linked) == (path.name != "nkn-root"), "missing or unexpected Go dependencies")
    return dict(result, runtime=runtime, linked=linked)


def report(args):
    inv = build()
    require(inv == json.loads(REPORT.read_bytes()), "refresh ARM lock inventory")
    rust, go, sums, notices = defaultdict(set), defaultdict(set), {}, {}
    for n, v, _, checksum in inv["rust"]:
        if checksum != "workspace":
            rust[n].add(v)
    for rows in inv["go"].values():
        for n, v, checksum in rows:
            if checksum.startswith("h1:") and (n, v) not in sums:
                go[n].add(v)
                sums[n, v] = checksum
                path = Path("cache/download") / n / "@v" / (v + ".zip")
                archive = next((cache/path for cache in args.go_cache if (cache/path).is_file()), None)
                require(archive, "missing module " + n)
                notices[n+"@"+v] = go_archive(archive, n+"@"+v, checksum)
            elif (n, v) in sums:
                require(sums[n, v] == checksum, "conflicting Go checksum")
    binaries = {name: read_binary(args.arm/name) for name in PROGRAMS}
    managed = args.managed
    manifest = json.loads((args.usage/"build.json").read_bytes())
    for name in ("rustsimhub-usage-checkin", "THIRD-PARTY-NOTICES.txt"):
        checked(args.usage/name, manifest["artifact_sha256"][name])
    checked(args.arm/"source.tar", manifest["source_archive_sha256"])
    stage = json.loads((managed/"inputs.json").read_bytes())
    for name, expected in stage["source_files"].items():
        require(not Path(name).is_absolute() and ".." not in Path(name).parts, "unsafe stage name")
        checked(managed/"stage"/name, expected)
    require(stage["source_files"], "missing managed input manifest")
    for name in ("nkn-root", "nkn-sdk-engine", "rustsimhub-usage-checkin"):
        is_managed = name != "rustsimhub-usage-checkin"
        binary = go_binary((managed if is_managed else args.usage)/name, sums, is_managed)
        binaries[name] = binary
        go["stdlib"].add(binary["runtime"])
    modules = json.loads((managed/"notices/modules.json").read_bytes())["modules"]
    declared = {(m["path"], m["version"]) for m in modules if m["license_files"]}
    linked = {(name, info["version"]) for name, info in binaries["nkn-sdk-engine"]["linked"].items()}
    require(declared == linked | {("github.com/Viper-Boss/RustSimHub/tools/nkn-engine", "v0.0.0")},
            "managed license closure")
    rust_licenses = rust_notices(inv["rust"], args.cargo_cache, args.inputs/"license-cache4")
    return dict(schema=1, release_approved=False, arm_source=manifest["revision"],
                managed_input_revision=stage["revision"], managed_inputs_sha256=sha((managed/"inputs.json").read_bytes()),
                managed_notices_sha256=sha((managed/"notices/THIRD-PARTY-NOTICES.txt").read_bytes()),
                usage_notice_sha256=manifest["artifact_sha256"]["THIRD-PARTY-NOTICES.txt"],
                license_pins_sha256=sha((ROOT/"docs/dependencies/rust-license-sources.json").read_bytes()),
                inventory_sha256=sha(REPORT.read_bytes()), sources=inv["inputs_sha256"],
                scope="ARM default inventory plus observed ELF NEEDED and Go build info, not a release clearance",
                rust_texts=rust_licenses, rust_declaration_only=sorted(k for k,v in rust_licenses.items() if not v),
                go_texts=notices, binaries=binaries, runtime_bindings=LIBS, debian=native_packages(args.inputs),
                osv={eco: screen(args.inputs/f"osv-{eco}.zip", eco, targets)
                     for eco, targets in [("crates.io", rust), ("Go", go)]})


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    for option in ("arm", "usage", "managed", "inputs", "cargo-cache"):
        cli.add_argument("--" + option, type=Path, required=True)
    cli.add_argument("--go-cache", action="append", type=Path, required=True)
    data = report(cli.parse_args())
    print(json.dumps(data, sort_keys=True, indent=2))
