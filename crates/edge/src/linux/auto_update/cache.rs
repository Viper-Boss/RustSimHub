// SPDX-License-Identifier: AGPL-3.0-only
//! One resumable download. Never walk /var/tmp or truncate through a link.
use rustix::fs::{openat, unlinkat, AtFlags, Mode, OFlags};
use std::{
    fs::{DirBuilder, File},
    io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
    time::{Duration, SystemTime},
};

const PART: &str = "package.part";
const MAX_IDLE: Duration = Duration::from_secs(24 * 3600);

fn directory(path: &Path) -> io::Result<File> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let dir = File::from(rustix::fs::open(path, flags, Mode::empty())?);
    let meta = dir.metadata()?;
    if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o7777 != 0o700 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(dir)
}

fn locked_part(dir: &File, extra: OFlags) -> io::Result<File> {
    let flags = OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK | extra;
    let file = File::from(openat(dir, PART, flags, Mode::from_raw_mode(0o600))?);
    // The lock follows the file through verification, serving and installation.
    file.try_lock().map_err(io::Error::from)?;
    let meta = file.metadata()?;
    if !meta.is_file()
        || meta.nlink() != 1
        || meta.uid() != rustix::process::geteuid().as_raw()
        || meta.mode() & 0o7777 != 0o600
        || meta.dev() != dir.metadata()?.dev()
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

pub(super) fn open(path: &Path, truncate: bool) -> io::Result<File> {
    match DirBuilder::new().mode(0o700).create(path) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
        _ => {}
    }
    let file = locked_part(&directory(path)?, OFlags::CREATE)?;
    if truncate {
        file.set_len(0)?;
    }
    Ok(file)
}

pub(super) fn expire(path: &Path, now: SystemTime) -> io::Result<()> {
    let dir = directory(path)?;
    let file = locked_part(&dir, OFlags::empty())?;
    if now
        .duration_since(file.metadata()?.modified()?)
        .is_ok_and(|age| age >= MAX_IDLE)
    {
        unlinkat(&dir, PART, AtFlags::empty())?;
        dir.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write, os::unix::fs::symlink};

    #[test]
    fn expires_only_idle_unheld_part() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("updates");
        let part = path.join(PART);
        let mut file = open(&path, false).unwrap();
        file.write_all(b"download").unwrap();
        fs::write(path.join("other"), b"keep").unwrap();
        let modified = file.metadata().unwrap().modified().unwrap();
        let later = modified + MAX_IDLE;
        assert!(expire(&path, later).is_err());
        assert!(open(&path, true).is_err());
        drop(file);
        expire(&path, modified - Duration::from_secs(1)).unwrap();
        expire(&path, later - Duration::from_secs(1)).unwrap();
        assert_eq!(fs::read(&part).unwrap(), b"download");
        expire(&path, later).unwrap();
        assert!(!part.exists());
        assert_eq!(fs::read(path.join("other")).unwrap(), b"keep");
    }

    #[test]
    fn links_cannot_be_truncated_or_expired() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("updates");
        let part = path.join(PART);
        let target = base.path().join("outside");
        open(&path, false).unwrap().write_all(b"keep").unwrap();
        fs::rename(&part, &target).unwrap();
        let later = SystemTime::now() + MAX_IDLE + Duration::from_secs(2);
        fs::hard_link(&target, &part).unwrap();
        assert!(open(&path, true).is_err());
        assert!(expire(&path, later).is_err());
        fs::remove_file(&part).unwrap();
        symlink(&target, &part).unwrap();
        assert!(open(&path, true).is_err());
        assert!(expire(&path, later).is_err());
        assert!(part.is_symlink());
        fs::remove_file(&part).unwrap();
        fs::rename(&target, &part).unwrap();
        let alias = base.path().join("alias");
        symlink(&path, &alias).unwrap();
        assert!(open(&alias, true).is_err());
        assert!(expire(&alias, later).is_err());
        assert_eq!(fs::read(part).unwrap(), b"keep");
    }
}
