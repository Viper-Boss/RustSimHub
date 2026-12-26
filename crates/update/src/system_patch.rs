// SPDX-License-Identifier: AGPL-3.0-only
//! Slot-local signed system patches. No archive extraction, shell or caller-supplied destinations.
//! An older device can use the independently authenticated matching updater in maintenance mode.
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rustsimhub_update::{
    store::{read_checked, read_root_release_key, write_new},
    Error, BOARD,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, Error>;
const MAGIC: &[u8; 8] = b"RSHPAT01";
const LIMIT: usize = 256 * 1024;
const UNITS: &str = "etc/systemd/system";
const FLOOR: &str = "etc/systemd/system/.rustsimhub-patch-epoch";
const INBOX: &str = "/run/rustsimhub-system.rshpatch";
const HEADLESS: &str = "etc/systemd/system.conf.d/85-rustsimhub-headless.conf";
const ORDER: &str = "etc/systemd/system/rustsimhub-ab-storage.service.d/91-early.conf";
struct Item {
    path: &'static str,
    data: &'static [u8],
    mode: u32, // Zero denotes a reviewed relative unit symlink.
    previous: Option<&'static str>,
}
macro_rules! overlay {
    ($path:literal, $mode:expr, $old:expr) => {
        Item {
            path: $path,
            mode: $mode,
            previous: $old,
            data: include_bytes!(concat!("../../../firmware/system/overlay/", $path)),
        }
    };
}
const FILES: &[Item] = &[
    overlay!(
        "etc/systemd/system.conf.d/85-rustsimhub-headless.conf",
        0o644,
        None
    ),
    Item {
        path: ORDER,
        mode: 0o644,
        previous: None,
        data: include_bytes!("../../../firmware/system/update-health/ab-storage-order.conf"),
    },
    Item {
        path: r"etc/systemd/system/opt-rustsimhub-web\x2dupdate.mount.d/91-early.conf",
        mode: 0o644,
        previous: None,
        data: include_bytes!("../../../firmware/system/update-health/web-spool-order.conf"),
    },
    overlay!(
        "usr/local/libexec/rustsimhub-ab-storage",
        0o755,
        Some("b8c9b96bf63e4e0b73f07ca6fc0dad29941f1d2323e83f140e561648e98ca0dd")
    ),
    overlay!(
        "usr/local/libexec/rustsimhub-firmware-slot",
        0o755,
        Some("e864401186e2d9ee81377b92b99ad49cfb2338d162ad2b757717729f7a96f375")
    ),
    overlay!(
        "etc/systemd/system/rustsimhub-ab-health.service",
        0o644,
        Some("0a989e190245b0ae577cc5669c5d2c92fd27e5c9fca1fc23f737e13795f0e33b")
    ),
    overlay!(
        "etc/systemd/system/rustsimhub-ab-health.timer",
        0o644,
        Some("82eec4fbb798e9944a8a0551a90a081395c4b200f532fbf1474cdeff4570141a")
    ),
    overlay!("usr/local/libexec/rustsimhub-device-health", 0o755, None),
    overlay!(
        "etc/systemd/system/rustsimhub-device-health.service",
        0o644,
        None
    ),
    overlay!(
        "etc/systemd/system/rustsimhub-device-health.timer",
        0o644,
        None
    ),
    overlay!(
        "etc/systemd/system/rustsimhub-shutdown-watch.service",
        0o644,
        None
    ),
    Item {
        path: "etc/systemd/system/sysinit.target.wants/rustsimhub-ab-health.timer",
        mode: 0,
        data: b"../rustsimhub-ab-health.timer",
        previous: None,
    },
    Item {
        path: "etc/systemd/system/timers.target.wants/rustsimhub-device-health.timer",
        mode: 0,
        data: b"../rustsimhub-device-health.timer",
        previous: None,
    },
    Item {
        path: "etc/systemd/system/shutdown.target.wants/rustsimhub-shutdown-watch.service",
        mode: 0,
        data: b"../rustsimhub-shutdown-watch.service",
        previous: None,
    },
];

fn payload(epoch: u64, board: &str) -> Vec<u8> {
    let mut bytes = MAGIC.to_vec();
    bytes.extend(epoch.to_be_bytes());
    bytes.extend(b"RustSimHub.SystemPatch.v1\0");
    bytes.extend(board.as_bytes());
    bytes.push(0);
    for item in FILES {
        bytes.extend(item.path.as_bytes());
        bytes.push(0);
        bytes.extend(item.mode.to_be_bytes());
        bytes.extend((item.data.len() as u64).to_be_bytes());
        bytes.extend(item.data);
    }
    bytes
}

fn issue(seed: &[u8; 32], epoch: u64, board: &str) -> Result<Vec<u8>> {
    let mut bytes = payload(epoch, board);
    if epoch == 0 || bytes.len() + 64 > LIMIT {
        return Err(Error::Invalid);
    }
    let sig = SigningKey::from_bytes(seed).sign(&bytes);
    bytes.extend(sig.to_bytes());
    Ok(bytes)
}

fn authenticate(bytes: &[u8], key: &[u8; 32], floor: u64) -> Result<u64> {
    if bytes.len() < 80 || bytes.len() > LIMIT {
        return Err(Error::Invalid);
    }
    let (body, signature) = bytes.split_at(bytes.len() - 64);
    let public = VerifyingKey::from_bytes(key).map_err(|_| Error::Signature)?;
    public
        .verify_strict(
            body,
            &Signature::from_slice(signature).map_err(|_| Error::Signature)?,
        )
        .map_err(|_| Error::Signature)?;
    let epoch = u64::from_be_bytes(body[8..16].try_into().map_err(|_| Error::Invalid)?);
    if epoch <= floor {
        return Err(Error::Rollback);
    }
    // Even a correctly signed envelope may not introduce new files, executable
    // contents, shell fragments or a cross-board target.
    if body != payload(epoch, BOARD) {
        return Err(Error::Integrity);
    }
    Ok(epoch)
}

fn owner() -> u32 {
    rustix::process::geteuid().as_raw()
}
fn check_dir(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path).map_err(|_| Error::Io)?;
    if !m.is_dir() || m.uid() != owner() || m.mode() & 0o022 != 0 {
        return Err(Error::Denied);
    }
    Ok(())
}
fn checked_parent(root: &Path, dest: &Path, create: bool) -> Result<()> {
    let mut parent = root.to_owned();
    let relative = dest
        .parent()
        .ok_or(Error::Denied)?
        .strip_prefix(root)
        .map_err(|_| Error::Denied)?;
    for part in relative.iter() {
        parent.push(part);
        if !parent.try_exists().map_err(|_| Error::Io)? {
            // Only the final drop-in or wants directory may be new.
            if parent != dest.parent().ok_or(Error::Denied)?
                || (parent.parent() != Some(root.join(UNITS).as_path())
                    && dest != root.join(HEADLESS))
                || fs::symlink_metadata(&parent).is_ok()
            {
                return Err(Error::Denied);
            }
            if !create {
                return Ok(());
            }
            fs::create_dir(&parent).map_err(|_| Error::Io)?;
            fs::set_permissions(&parent, fs::Permissions::from_mode(0o755))
                .map_err(|_| Error::Io)?;
            sync(parent.parent().ok_or(Error::Denied)?)?;
        }
        check_dir(&parent)?;
    }
    Ok(())
}

fn sync(path: &Path) -> Result<()> {
    File::open(path)
        .and_then(|f| f.sync_all())
        .map_err(|_| Error::Io)
}
fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Error::Io),
    }
}
fn floor(root: &Path) -> Result<u64> {
    let path = root.join(FLOOR);
    checked_parent(root, &path, false)?;
    if !present(&path)? {
        return Ok(0);
    }
    let bytes = read_checked(&path, 8)?;
    Ok(u64::from_be_bytes(
        bytes.try_into().map_err(|_| Error::Integrity)?,
    ))
}

struct Change {
    path: PathBuf,
    mode: u32,
    old: Option<Vec<u8>>,
    new: &'static [u8],
}
fn plan(root: &Path) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    for item in FILES {
        let path = root.join(item.path);
        checked_parent(root, &path, false)?;
        let old = if present(&path)? {
            if item.mode == 0 {
                let target = fs::read_link(&path).map_err(|_| Error::Denied)?;
                if target.as_os_str().as_encoded_bytes() != item.data {
                    return Err(Error::Denied);
                }
                continue;
            }
            let bytes = read_checked(&path, LIMIT)?;
            let m = fs::symlink_metadata(&path).map_err(|_| Error::Io)?;
            if m.mode() & 0o7777 != item.mode || m.gid() != rustix::process::getegid().as_raw() {
                return Err(Error::Denied);
            }
            if bytes == item.data
                || (item.path == ORDER
                    && bytes.strip_prefix(item.data).is_some_and(|tail| {
                        tail.starts_with(b"\n[Service]\n") || tail.starts_with(b"[Service]\n")
                    }))
            {
                // Preserve a board's pre-existing local service preflight.
                continue;
            }
            if item.previous != Some(format!("{:x}", Sha256::digest(&bytes)).as_str()) {
                return Err(Error::Integrity);
            }
            Some(bytes)
        } else {
            if item.previous.is_some() {
                return Err(Error::Denied);
            }
            None
        };
        changes.push(Change {
            path,
            mode: item.mode,
            old,
            new: item.data,
        });
    }
    Ok(changes)
}

fn publish(path: &Path, bytes: &[u8], mode: u32) -> Result<()> {
    let parent = path.parent().ok_or(Error::Denied)?;
    if mode == 0 {
        return symlink(
            std::str::from_utf8(bytes).map_err(|_| Error::Invalid)?,
            path,
        )
        .map_err(|_| Error::Io);
    }
    let mut nonce = [0u8; 8];
    getrandom::fill(&mut nonce).map_err(|_| Error::Io)?;
    let tmp = parent.join(format!(".rsh-patch-{:x}", u64::from_ne_bytes(nonce)));
    write_new(&tmp, bytes, false)?;
    let result = (|| {
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode)).map_err(|_| Error::Io)?;
        sync(&tmp)?;
        fs::rename(&tmp, path).map_err(|_| Error::Io)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn install(
    root: &Path,
    epoch: u64,
    changes: &[Change],
    reload: impl Fn(bool) -> Result<()>,
) -> Result<()> {
    let mut applied = 0;
    let result = (|| {
        for change in changes {
            checked_parent(root, &change.path, true)?;
            publish(&change.path, change.new, change.mode)?;
            applied += 1;
            sync(change.path.parent().ok_or(Error::Denied)?)?;
        }
        if !plan(root)?.is_empty() {
            return Err(Error::Integrity);
        }
        reload(true)?;
        // Commit the monotonic receipt last. Retrying an interrupted set is
        // idempotent: each target must be absent, original or exactly current.
        publish(&root.join(FLOOR), &epoch.to_be_bytes(), 0o600)
    })();
    if let Err(error) = result {
        let mut failed = false;
        for change in changes[..applied].iter().rev() {
            let restored = match &change.old {
                Some(bytes) => publish(&change.path, bytes, change.mode),
                None => fs::remove_file(&change.path).map_err(|_| Error::Io),
            };
            failed |= restored.is_err() || change.path.parent().is_none_or(|p| sync(p).is_err());
        }
        if applied > 0 {
            failed |= reload(false).is_err();
        }
        return Err(if failed { Error::Io } else { error });
    }
    sync(&root.join(UNITS))
}

fn service(args: &[&str]) -> Result<()> {
    let ok = Command::new("/usr/bin/timeout")
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .args(["-k", "2", "20"])
        .args(args)
        .status()
        .map_err(|_| Error::Io)?
        .success();
    if ok {
        Ok(())
    } else {
        Err(Error::Denied)
    }
}

fn check_slot_device(slot: &str) -> Result<()> {
    // Cross-check the immutable initramfs marker against the running root.
    // Do not open, enumerate or modify any raw partition contents.
    let mounted = Command::new("/usr/bin/findmnt")
        .env_clear()
        .args(["-rn", "-M", "/", "-o", "MAJ:MIN"])
        .output()
        .map_err(|_| Error::Io)?;
    if !mounted.status.success() {
        return Err(Error::Denied);
    }
    let device = std::str::from_utf8(&mounted.stdout)
        .map_err(|_| Error::Invalid)?
        .trim();
    if device.is_empty() || !device.bytes().all(|b| b.is_ascii_digit() || b == b':') {
        return Err(Error::Denied);
    }
    let sys = Path::new("/sys/dev/block").join(device);
    let real = sys.canonicalize().map_err(|_| Error::Denied)?;
    if real.parent()
        != Some(
            Path::new("/sys/class/block/mmcblk0")
                .canonicalize()
                .map_err(|_| Error::Denied)?
                .as_path(),
        )
    {
        return Err(Error::Denied);
    }
    let uevent = fs::read_to_string(sys.join("uevent")).map_err(|_| Error::Denied)?;
    let expected = format!("PARTNAME=RSH_{slot}");
    if !uevent.lines().any(|line| line == expected) {
        return Err(Error::Denied);
    }
    Ok(())
}

fn preflight() -> Result<()> {
    let tree = fs::read("/proc/device-tree/compatible").map_err(|_| Error::Denied)?;
    let wanted = match BOARD {
        "ufi003-v02" => b"thwc,ufi003".as_slice(),
        "ufi001c" => b"thwc,ufi001c".as_slice(),
        _ => return Err(Error::Board),
    };
    if !tree.split(|&v| v == 0).any(|v| v == wanted) {
        return Err(Error::Board);
    }
    read_checked(
        Path::new("/usr/share/rustsimhub/ab-system.json"),
        1024 * 1024,
    )?;
    let marker = read_checked(Path::new("/run/initramfs/rustsimhub-ab-boot"), 64)?;
    let parts = std::str::from_utf8(&marker)
        .map_err(|_| Error::Integrity)?
        .split_whitespace()
        .collect::<Vec<_>>();
    let [slot, generation, "stable"] = parts.as_slice() else {
        return Err(Error::Busy);
    };
    if !matches!(*slot, "A" | "B") || generation.parse::<u64>().unwrap_or(0) == 0 {
        return Err(Error::Invalid);
    }
    check_slot_device(slot)?;
    service(&["/usr/local/libexec/rustsimhub-state-check", "--read-only"])?;
    service(&[
        "/usr/bin/systemctl",
        "is-active",
        "--quiet",
        "rustsimhub-ab-storage.service",
    ])?;
    Ok(())
}

fn reload() -> Result<()> {
    service(&["/usr/bin/systemctl", "daemon-reload"])?;
    service(&[
        "/usr/bin/systemd-analyze",
        "verify",
        "--man=no",
        "rustsimhub-ab-storage.service",
        "rustsimhub-ab-health.timer",
        "rustsimhub-ab-health.service",
        "rustsimhub-device-health.timer",
        "rustsimhub-device-health.service",
        "rustsimhub-shutdown-watch.service",
    ])
}

// A config drop-in covers future boots. Also quiet the current manager before
// the first shutdown. Reset the temporary override if the receipt fails.
fn set_show_status(mode: &str) -> Result<()> {
    service(&[
        "/usr/bin/busctl",
        "call",
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
        "SetShowStatus",
        "s",
        mode,
    ])
}

pub fn dispatch(args: &[String]) -> Result<()> {
    if let [command, seed, epoch, out] = args {
        if command != "make-system-patch" {
            return Err(Error::Invalid);
        }
        let key = Zeroizing::new(read_checked(Path::new(seed), 32)?);
        let epoch = epoch.parse().map_err(|_| Error::Invalid)?;
        let bytes = issue(
            key.as_slice().try_into().map_err(|_| Error::Invalid)?,
            epoch,
            BOARD,
        )?;
        write_new(Path::new(out), &bytes, false)?;
        println!("signed system patch {BOARD} {epoch}");
        return Ok(());
    }
    if args != ["inspect-system-patch"] && args != ["apply-system-patch"] {
        return Err(Error::Invalid);
    }
    let root = Path::new("/");
    let lock = File::open(root.join(UNITS)).map_err(|_| Error::Io)?;
    fs2::FileExt::try_lock_exclusive(&lock).map_err(|_| Error::Busy)?;
    let epoch = authenticate(
        &read_checked(Path::new(INBOX), LIMIT)?,
        &read_root_release_key()?,
        floor(root)?,
    )?;
    preflight()?;
    let changes = plan(root)?;
    if args == ["apply-system-patch"] {
        let _snapshot_lock = rustsimhub_update::admission::save_config_snapshot()?;
        install(root, epoch, &changes, |applying| {
            reload()?;
            set_show_status(if applying { "no" } else { "" })
        })?;
    }
    println!(
        "{}",
        serde_json::json!({"verified":true,"board":BOARD,"patch_epoch":epoch,
        "files":changes.len(),"applied":args==["apply-system-patch"],"scope":"running-root"})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for item in FILES {
            let path = dir.path().join(item.path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            if item.previous.is_some() {
                publish(&path, item.data, item.mode).unwrap()
            }
        }
        dir
    }

    #[test]
    fn only_exact_authorized_maintenance_templates() {
        let seed = [31; 32];
        let public = SigningKey::from_bytes(&seed).verifying_key().to_bytes();
        let bytes = issue(&seed, 42, BOARD).unwrap();
        assert_eq!(authenticate(&bytes, &public, 41), Ok(42));
        assert_eq!(authenticate(&bytes, &public, 42), Err(Error::Rollback));
        assert_eq!(
            authenticate(&issue(&seed, 43, "wrong-board").unwrap(), &public, 41),
            Err(Error::Integrity)
        );
        assert!(authenticate(&bytes, &[21; 32], 41).is_err());
        let mut forged = bytes;
        forged[58] ^= 1;
        assert_eq!(authenticate(&forged, &public, 0), Err(Error::Signature));
        forged.truncate(forged.len() - 64);
        let signature = SigningKey::from_bytes(&seed).sign(&forged);
        forged.extend(signature.to_bytes());
        assert_eq!(authenticate(&forged, &public, 0), Err(Error::Integrity));
        assert!(dispatch(&["apply-system-patch".into(), "/dev/other".into()]).is_err());
    }

    #[test]
    fn reload_failure_restores_originals_and_leaves_floor() {
        let dir = fixture();
        let root = dir.path();
        let mut changes = plan(root).unwrap();
        let old = root.join("usr/local/libexec/rustsimhub-firmware-slot");
        let saved = fs::read(&old).unwrap();
        fs::write(&old, b"old").unwrap();
        changes.insert(
            0,
            Change {
                path: old.clone(),
                mode: 0o755,
                old: Some(b"old".to_vec()),
                new: FILES
                    .iter()
                    .find(|i| i.path.ends_with("-firmware-slot"))
                    .unwrap()
                    .data,
            },
        );
        let actions = std::cell::RefCell::new(Vec::new());
        assert!(install(root, 7, &changes, |apply| {
            actions.borrow_mut().push(apply);
            if apply {
                Err(Error::Denied)
            } else {
                Ok(())
            }
        })
        .is_err());
        assert_eq!(actions.into_inner(), [true, false]);
        assert_eq!(floor(root), Ok(0));
        assert_eq!(fs::read(&old).unwrap(), b"old");
        assert!(!root.join(ORDER).exists());
        assert!(!root.join(HEADLESS).exists());
        assert!(plan(root).is_err());
        install(root, 7, &changes, |_| Ok(())).unwrap();
        assert_eq!(fs::read(old).unwrap(), saved);
        assert_eq!(floor(root), Ok(7));
        assert!(plan(root).unwrap().is_empty());
    }

    #[test]
    fn manager_drop_in_is_narrow_and_preserves_local_policy() {
        let dir = fixture();
        let root = dir.path();
        let file = root.join(HEADLESS);
        let parent = file.parent().unwrap();
        fs::remove_dir(parent).unwrap();
        assert!(checked_parent(root, &parent.join("other.conf"), true).is_err());
        let changes = plan(root).unwrap();
        assert!(!parent.exists());
        install(root, 8, &changes, |_| Ok(())).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"[Manager]\nShowStatus=no\n");
        assert!(plan(root).unwrap().is_empty());
        fs::write(&file, "[Manager]\nShowStatus=yes\n").unwrap();
        assert!(plan(root).is_err());
        fs::remove_file(&file).unwrap();
        fs::remove_dir(parent).unwrap();
        symlink(root.join(UNITS), parent).unwrap();
        assert!(plan(root).is_err());
        assert_eq!(floor(root), Ok(8));
    }

    #[test]
    fn modified_units_and_symlinks_block_even_before_mutating() {
        let dir = fixture();
        let root = dir.path();
        let order = root.join(ORDER);
        fs::write(&order, "[Unit]\n").unwrap();
        assert!(plan(root).is_err());
        fs::remove_file(&order).unwrap();
        symlink(root.join("absent"), &order).unwrap();
        assert!(plan(root).is_err());
        fs::remove_file(&order).unwrap();
        let parent = order.parent().unwrap();
        fs::remove_dir(parent).unwrap();
        symlink(root, parent).unwrap();
        assert!(plan(root).is_err());
        assert_eq!(floor(root), Ok(0));
    }
}
