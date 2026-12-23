# Install, upgrade and recover

[中文](install-and-recover.md)　·　[Compatibility and recovery](compatibility.md#english)　·　[Known limitations](known-limitations.md#english)　·　[Repository](../../README.en.md)

`rustsimhub_release.py` is the single entry point for installing and recovering. It checks the release signature, the files and your full backup first, and prints the steps only when everything passes. Any mismatch stops it with a reason.

The tool only checks. It opens no USB device, uses no network and writes nothing to a stick. RustFlashKit does the writing for installs and recoveries, and the stick's own web console does it for upgrades.

> **Current state**　There is no official release with a signed manifest yet, and the release public key has not been published. The existing `ufi001c-ab-131-preview` has no `release.json`; check it with its own `SHA256SUMS.txt`. `verify`, `boards`, `install` and `upgrade` become usable for real releases once the key and a release with a manifest are published. `backup` and `recover` already work with your own backups.

## Before you start

1. Install Python 3.9 or newer. Nothing else is needed. On Windows, use `py` in place of `python3`.
2. Download [`tools/release/rustsimhub_release.py`](../../tools/release/rustsimhub_release.py) from this repository. The single file is enough.
3. Put the release files, `release.json` and `release.sig` in one empty folder.
4. Get the release public key from a trusted channel other than the release itself. A key stored next to the files proves nothing.

In the examples, `RELEASE_KEY` is the public key file or its 64 hex digits, and `BACKUP_SHA256` is the digest you noted when the backup was made.

Go by the marking on the circuit board. The chip, the case and the baseband label are not enough.

| `--pcb`, marking on the board | `--board` |
| --- | --- |
| UFI003_MB_V02 | `ufi003-v02` |
| UFI001C_MB_V01 | `ufi001c` |

Add `--lang en` for English only, or `--json` for machine-readable output. Exit code 0 means passed and 2 means refused.

## Check the release files

```sh
python3 rustsimhub_release.py verify downloads --key RELEASE_KEY
```

This checks the manifest signature, the size and SHA-256 of every file, and the inner signature and board of each application package. Files outside the manifest are refused as well. RustFlashKit checks the `.rshpack` package's own signature again on import.

## See the compatibility and recovery list

```sh
python3 rustsimhub_release.py boards downloads --key RELEASE_KEY
```

This shows the tested state and the ways to recover for each board, storage size and hardware revision. It is signed with the release and matches [Compatibility and recovery](compatibility.md#english).

## First install

A first install erases the old system. **Make a full eMMC backup and confirm that it reads back before you begin.**

```sh
python3 rustsimhub_release.py backup backup.img --sha256 BACKUP_SHA256 --storage 4
```

This reads the whole backup and checks its digest, both partition tables, and that the baseband, NV, calibration and boot partitions are all there. Then check the install itself:

```sh
python3 rustsimhub_release.py install downloads --key RELEASE_KEY --board ufi001c --pcb UFI001C_MB_V01 --storage 4 --backup backup.img --backup-sha256 BACKUP_SHA256
```

When it passes, it prints the steps, the ways to recover and the known limitations for this board. It stops if the marking is not on the compatibility list, if there is no matching system package, if the backup has the wrong capacity, or if the backup shows an A/B system already.

## Upgrade a stick that runs RustSimHub

```sh
python3 rustsimhub_release.py upgrade downloads --key RELEASE_KEY --board ufi001c --storage 4 --current 206
```

`--current` is the version shown under Firmware update (固件更新) in the web console. When it passes, choose the matching `.rshapp` there. The stick verifies the signature again and returns to the previous version if its health check fails.

## Recover

```sh
python3 rustsimhub_release.py recover backup.img --sha256 BACKUP_SHA256
```

Work from the smallest step up:

1. **An application update failed.** Wait for the automatic return to the previous version. No flashing is needed.
2. **The A/B system still boots.** Local root on the stick switches to the other slot.
3. **The stick does not boot.** Restore the system partitions from a full backup of the same stick.

The tool first identifies the system in the backup and then gives matching steps. A factory backup cannot simply be written back to an installed stick, and there are no steps back to factory firmware yet. Keep that backup anyway.

The tool lists each restorable system partition with its first sector, sector count and SHA-256 so you can check the read-back. Baseband, NV, calibration and boot-chain partitions are listed under “Never write” and keep what is on the stick.

To bring back only messages, call history and settings, use an encrypted backup. See [Encrypted backup and recovery](../encrypted-identity-recovery.md) (Chinese).

## When it refuses

| Message | What to do |
| --- | --- |
| Signature does not match the public key | Stop. Download again from the official release page and check the key through another channel |
| A file differs from the signed manifest | Download that file again. If it still differs, do not use it |
| Marking not on the compatibility list | Do not install. Similar markings and other revisions can use a different boot chain and partition layout |
| No matching file | Do not use files for another board or capacity |
| Backup digest differs or backup incomplete | Make a new full backup and continue only after it passes |
| A/B system already installed | Upgrade instead, so the data is kept |
| Not newer than the installed version | The stick refuses downgrades. Use a newer release |

## Maintainers: make a release

Run this on Linux once the release folder is ready. The seed file must have mode 0600. It reaches OpenSSL through a pipe and is never copied into the release folder.

```sh
python3 tools/release/make_release.py sign downloads --version 207 --channel preview --source-commit FULL_COMMIT --seed PRIVATE_SEED --asset rustsimhub-ufi001c-207.rshapp:application:ufi001c:4 --asset system.rshpack:system:ufi001c:4
```

It writes `release.json` and `release.sig`, then repeats the user's check and removes both files if that fails. It does not upload, tag or publish anything.

Boards and storage sizes without device evidence in [`boards.json`](../../tools/release/boards.json) cannot get install files. `--channel stable` is refused while [`limits.json`](../../tools/release/limits.json) still holds items that block a stable release. Change an item only after device evidence exists, then run `make_release.py pages` to refresh both list pages.
