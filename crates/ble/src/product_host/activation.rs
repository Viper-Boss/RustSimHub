// SPDX-License-Identifier: AGPL-3.0-only
//! One explicit activation. Never read marker contents or connect to Core here.
use crate::{core_channel::CORE_SOCKET, Error};
use std::{
    fs::{symlink_metadata, Metadata},
    future::Future,
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::Path,
    time::Duration,
};

const SWITCH: &str = "/run/rustsimhub-ble.enabled";

// A read-only bind still pins an unlinked inode. Require its single directory
// entry to survive, and retire on rename, metadata change or endpoint rollover.
#[derive(PartialEq, Eq)]
struct Stamp(u64, u64, i64, i64);
fn stamp(m: Metadata) -> Stamp {
    Stamp(m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
}

pub(crate) fn monitor<'a>(
    marker: &'a Path,
    owner: u32,
    socket: &'a Path,
    core: u32,
    group: u32,
) -> Result<impl Future<Output = ()> + 'a, Error> {
    let snapshot = move || {
        let flag = symlink_metadata(marker).ok()?;
        if !flag.is_file()
            || flag.uid() != owner
            || flag.mode() & 0o7022 != 0
            || flag.nlink() != 1
            || flag.len() != 0
        {
            return None;
        }
        let endpoint = symlink_metadata(socket).ok()?;
        if !endpoint.file_type().is_socket()
            || endpoint.uid() != core
            || endpoint.gid() != group
            || endpoint.mode() & 0o7777 != 0o660
            || endpoint.nlink() != 1
        {
            return None;
        }
        Some((stamp(flag), stamp(endpoint)))
    };
    let initial = snapshot().ok_or(Error::Unavailable)?;
    Ok(async move {
        while snapshot().as_ref() == Some(&initial) {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
}

/// The product entry point has no path arguments or environment fallback.
pub fn installed_stop(core: u32) -> Result<impl Future<Output = ()>, Error> {
    use rustix::fs::{statvfs, StatVfsMountFlags};
    if !statvfs(SWITCH).is_ok_and(|fs| fs.f_flag.contains(StatVfsMountFlags::RDONLY)) {
        return Err(Error::Unavailable);
    }
    monitor(
        Path::new(SWITCH),
        0,
        Path::new(CORE_SOCKET),
        core,
        rustix::process::getegid().as_raw(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::{
            fs::{symlink, PermissionsExt},
            net::UnixListener,
        },
    };

    #[test]
    fn missing_or_ambiguous_activation_is_denied_before_dbus() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ble.enabled");
        let socket = dir.path().join("core.sock");
        let uid = rustix::process::geteuid().as_raw();
        let gid = rustix::process::getegid().as_raw();
        let enabled = || monitor(&marker, uid, &socket, uid, gid).is_ok();
        fs::write(&marker, []).unwrap();
        fs::set_permissions(&marker, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!enabled());
        let _listener = UnixListener::bind(&socket).unwrap();
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(!enabled());
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o660)).unwrap();
        assert!(enabled());
        assert!(monitor(&marker, uid ^ 1, &socket, uid, gid).is_err());
        assert!(monitor(&marker, uid, &socket, uid ^ 1, gid).is_err());
        assert!(monitor(&marker, uid, &socket, uid, gid ^ 1).is_err());
        let other = dir.path().join("other");
        fs::hard_link(&marker, &other).unwrap();
        assert!(!enabled());
        fs::remove_file(&other).unwrap();
        fs::set_permissions(&marker, fs::Permissions::from_mode(0o620)).unwrap();
        assert!(!enabled());
        fs::set_permissions(&marker, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&marker, b"off").unwrap();
        assert!(!enabled());
        fs::remove_file(&marker).unwrap();
        assert!(!enabled());
        fs::write(&other, []).unwrap();
        symlink(&other, &marker).unwrap();
        assert!(!enabled());
    }
}
