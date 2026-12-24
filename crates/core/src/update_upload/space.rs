// SPDX-License-Identifier: AGPL-3.0-only
//! Authenticated update preview only. The updater remeasures after upload and
//! reclamation, then checks its stopped-writer snapshot again before backup.
use super::*;

pub(super) fn sample(inbox: &Path, free: u64) -> Option<Value> {
    // rustsimhub-core.service exposes only the Core bind mount for state.
    // The health profile additionally binds web-update/inbox into it.
    measure(
        inbox,
        Path::new("/var/lib/rustsimhub-core/state"),
        Path::new("/opt/rustsimhub/versions"),
        Path::new("/opt/rustsimhub/web-update"),
        0,
        free,
    )
}

fn measure(
    inbox: &Path,
    state: &Path,
    versions: &Path,
    spool: &Path,
    root_uid: u32,
    free: u64,
) -> Option<Value> {
    let core_uid = rustix::process::geteuid().as_raw();
    let actual = update_space::checked_inbox(versions, spool, core_uid, root_uid)?;
    let bound = fs::symlink_metadata(inbox).ok()?;
    // A missing bind can leave a perfectly valid directory on another disk,
    // or even a different directory on the right disk.
    if !bound.is_dir() || (bound.dev(), bound.ino()) != (actual.dev(), actual.ino()) {
        return None;
    }
    let databases = update_space::database_bytes(state)?;
    Some(json!({
        "format":1, "same_volume":true,
        "available_bytes":free, "reserve_bytes":update_space::RESERVE_BYTES,
        "database_bytes":databases
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn preview_has_only_aggregate_data_and_requires_the_real_inbox() {
        let root = tempfile::tempdir().unwrap();
        let uid = rustix::process::geteuid().as_raw();
        let versions = root.path().join("versions");
        let spool = root.path().join("web-update");
        let inbox = spool.join("inbox");
        let backup = spool.join("backup");
        let state = root.path().join("state");
        for (dir, mode) in [
            (&versions, 0o755),
            (&spool, 0o755),
            (&inbox, 0o700),
            (&backup, 0o700),
            (&state, 0o700),
        ] {
            fs::create_dir(dir).unwrap();
            fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
        }
        let preview = |bound: &Path| measure(bound, &state, &versions, &spool, uid, 0);
        assert_eq!(preview(&inbox), None, "unknown primary DB");
        fs::write(state.join("store.sqlite3"), [0; 8]).unwrap();
        fs::write(state.join("store.sqlite3-wal"), [0; 7]).unwrap();
        assert_eq!(
            preview(&inbox),
            Some(json!({
                "format":1, "same_volume":true, "available_bytes":0,
                "reserve_bytes":16*1024*1024, "database_bytes":15
            }))
        );
        assert_eq!(preview(&state), None, "wrong bind on same filesystem");
        let link = root.path().join("link");
        symlink(&inbox, &link).unwrap();
        assert_eq!(preview(&link), None);
        fs::set_permissions(&backup, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(preview(&inbox), None, "unsafe backup directory");
    }
}
