// SPDX-License-Identifier: AGPL-3.0-only
//! Shared accounting for the authenticated preview and the updater's live
//! preflight. The preview never opens a database or changes its journal.
use rustix::fs::{open, openat, statat, AtFlags, FileType, Mode, OFlags};
use std::{os::fd::AsFd, os::unix::fs::MetadataExt, path::Path};

pub const RESERVE_BYTES: u64 = 16 * 1024 * 1024;

/// Additional bytes at one stage. Before admission the uploaded package
/// already occupies space, so a preview taken before upload adds it once more.
pub fn required_bytes(package: u64, databases: u64) -> Option<u64> {
    package.checked_add(databases)?.checked_add(RESERVE_BYTES)
}

/// Validate the same layout for the Core estimate and root preflight.
/// Only stat the backup directory itself. Its contents are private to root.
pub fn checked_inbox(
    versions: &Path,
    spool: &Path,
    core_uid: u32,
    root_uid: u32,
) -> Option<std::fs::Metadata> {
    let versions = std::fs::symlink_metadata(versions).ok()?;
    if !versions.is_dir() || versions.uid() != root_uid || versions.mode() & 0o022 != 0 {
        return None;
    }
    let check = |path: &Path, uid, mode| {
        let dir = std::fs::symlink_metadata(path).ok()?;
        (dir.is_dir()
            && dir.uid() == uid
            && dir.mode() & 0o7777 == mode
            && dir.dev() == versions.dev())
        .then_some(dir)
    };
    check(spool, root_uid, 0o755)?;
    check(&spool.join("backup"), root_uid, 0o700)?;
    check(&spool.join("inbox"), core_uid, 0o700)
}

fn size(dir: &impl AsFd, name: &str, optional: bool) -> Option<u64> {
    match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat)
            if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
                && stat.st_nlink == 1 =>
        {
            u64::try_from(stat.st_size).ok()
        }
        Err(rustix::io::Errno::NOENT) if optional => Some(0),
        _ => None,
    }
}

/// Count possible checkpoint growth while writers are live. The primary DB
/// is required; WALs and the forwarding store may not have been created yet.
pub fn database_bytes(state: &Path) -> Option<u64> {
    let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY;
    let dir = open(state, flags, Mode::empty()).ok()?;
    let total =
        size(&dir, "store.sqlite3", false)?.checked_add(size(&dir, "store.sqlite3-wal", true)?)?;
    match openat(&dir, "forwarding", flags, Mode::empty()) {
        Ok(out) => total
            .checked_add(size(&out, "outbox.sqlite3", true)?)?
            .checked_add(size(&out, "outbox.sqlite3-wal", true)?),
        Err(rustix::io::Errno::NOENT) => Some(total),
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn live_size_counts_both_stores_and_wals_without_following_links() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let db = root.join("store.sqlite3");
        let out = root.join("forwarding");
        assert_eq!(database_bytes(root), None);
        fs::write(&db, [0; 8]).unwrap();
        assert_eq!(database_bytes(root), Some(8));
        fs::write(root.join("store.sqlite3-wal"), [0; 4]).unwrap();
        fs::create_dir(&out).unwrap();
        assert_eq!(database_bytes(root), Some(12));
        fs::write(out.join("outbox.sqlite3"), [0; 2]).unwrap();
        fs::write(out.join("outbox.sqlite3-wal"), [0; 1]).unwrap();
        assert_eq!(database_bytes(root), Some(15));
        fs::rename(&out, root.join("other")).unwrap();
        symlink("other", &out).unwrap();
        assert_eq!(database_bytes(root), None);
        fs::remove_file(&out).unwrap();
        fs::remove_file(&db).unwrap();
        symlink("store.sqlite3-wal", &db).unwrap();
        assert_eq!(database_bytes(root), None);
        fs::remove_file(&db).unwrap();
        fs::hard_link(root.join("store.sqlite3-wal"), &db).unwrap();
        assert_eq!(database_bytes(root), None);
    }

    #[test]
    fn trial_counts_the_staged_package_twice_but_reserves_once() {
        const MIB: u64 = 1024 * 1024;
        let package = 22 * MIB;
        let available = 58 * MIB;
        assert_eq!(required_bytes(package, 0), Some(38 * MIB));
        let after_upload = required_bytes(package, 4 * MIB).unwrap();
        assert_eq!(after_upload - (available - package), 6 * MIB);
        assert_eq!(required_bytes(u64::MAX, 1), None);
        assert_eq!(required_bytes(1, u64::MAX - 1), None);
    }
}
