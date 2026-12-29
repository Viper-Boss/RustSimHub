// SPDX-License-Identifier: AGPL-3.0-only
//! The helper's read-only mount exposes just a directory and an empty stop
//! marker, never the participation ledger, Core state, or signing material.
use rustix::fs::{mkdirat, open, openat, unlinkat, AtFlags, Mode, OFlags};
use std::{
    fs::{File, Permissions},
    io::{Error, ErrorKind, Result},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};

const DIRECTORY: &str = "usage-checkin-control";
const STOP: &str = "disabled";
const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

pub(super) struct Control(File);

fn check(ok: bool) -> Result<()> {
    ok.then_some(())
        .ok_or_else(|| Error::from(ErrorKind::PermissionDenied))
}

fn owned(file: &File) -> Result<u32> {
    let meta = file.metadata()?;
    check(meta.uid() == rustix::process::geteuid().as_raw())?;
    Ok(meta.mode() & 0o7777)
}

impl Control {
    /// Every fresh change starts closed. Failures before durable readback
    /// leave the helper stopped. Never change the mode of the parent state.
    pub(super) fn pause(state: &Path) -> Result<Self> {
        let parent = File::from(open(state, DIR_FLAGS, Mode::empty())?);
        check(owned(&parent)? & 0o022 == 0)?;
        match mkdirat(&parent, DIRECTORY, Mode::RWXU) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => (),
            Err(e) => return Err(e.into()),
        }
        let dir = File::from(openat(&parent, DIRECTORY, DIR_FLAGS, Mode::empty())?);
        fs2::FileExt::try_lock_exclusive(&dir)?;
        let mode = owned(&dir)?;
        // An interrupted first publication may have left a private directory.
        check(matches!(mode, 0o700 | 0o711))?;
        let control = Self(dir);
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        match openat(&control.0, STOP, flags, Mode::RUSR | Mode::WUSR) {
            Ok(fd) => File::from(fd).sync_all()?,
            Err(rustix::io::Errno::EXIST) => control.validate_stop()?,
            Err(e) => return Err(e.into()),
        }
        control.0.sync_all()?;
        if mode == 0o700 {
            control.0.set_permissions(Permissions::from_mode(0o711))?;
            control.0.sync_all()?;
        }
        parent.sync_all()?;
        Ok(control)
    }

    fn validate_stop(&self) -> Result<()> {
        let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let file = File::from(openat(&self.0, STOP, flags, Mode::empty())?);
        let meta = file.metadata()?;
        check(meta.is_file() && meta.len() == 0 && meta.nlink() == 1 && owned(&file)? == 0o600)
    }

    pub(super) fn resume(self) -> Result<()> {
        self.validate_stop()?;
        unlinkat(&self.0, STOP, AtFlags::empty())?;
        self.0.sync_all()
    }
}
