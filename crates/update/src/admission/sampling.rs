// SPDX-License-Identifier: AGPL-3.0-only
//! The health sampler takes a non-blocking exclusive flock on its runtime
//! directory (fd 8). Coordinate with that existing lock, not the timer:
//! a missed sample is harmless, a timer left stopped after a crash is not.
use super::{denied_io, Error, File, MetadataExt, OpenOptions, OpenOptionsExt, Path, Result};
use fs2::FileExt;
use rustix::fs::{openat, Mode, OFlags};
use std::time::{Duration, Instant};

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::CLOEXEC)
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK);

#[must_use = "keep the sampler guard until the update has finished"]
pub struct SamplingGuard {
    _directory: Option<File>,
}

impl SamplingGuard {
    /// Never create paths, start units or wait indefinitely. An old system
    /// without the sampler (or before its first tick) has no directory yet.
    pub fn acquire() -> Result<Self> {
        if rustix::process::geteuid().as_raw() != 0 {
            return Err(Error::Denied);
        }
        acquire_in(Path::new("/run/rustsimhub"), 0, Duration::from_secs(3))
            .inspect_err(|error| eprintln!("update preflight health sampler: {error:?}"))
    }
}

fn check(dir: &File, uid: u32) -> Result<()> {
    let m = denied_io(dir.metadata())?;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o7777 != 0o755 {
        return Err(Error::Denied);
    }
    Ok(())
}

fn acquire_in(parent: &Path, uid: u32, budget: Duration) -> Result<SamplingGuard> {
    let legacy = SamplingGuard { _directory: None };
    let parent = match OpenOptions::new()
        .read(true)
        .custom_flags(DIRECTORY.bits() as i32)
        .open(parent)
    {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(legacy),
        Err(_) => return Err(Error::Denied),
    };
    check(&parent, uid)?;
    let open = || openat(&parent, "health", DIRECTORY, Mode::empty());
    let dir = match open() {
        Ok(fd) => File::from(fd),
        Err(rustix::io::Errno::NOENT) => return Ok(legacy),
        Err(_) => return Err(Error::Denied),
    };
    check(&dir, uid)?;
    let start = Instant::now();
    loop {
        match FileExt::try_lock_shared(&dir) {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                let left = budget.saturating_sub(start.elapsed());
                if left.is_zero() {
                    return Err(Error::Busy);
                }
                std::thread::sleep(left.min(Duration::from_millis(100)));
            }
            Err(_) => return Err(Error::Io),
        }
    }
    // An old inode no longer serializes a restarted sampler.
    let current = File::from(open().map_err(|_| Error::Busy)?);
    check(&current, uid)?;
    let now = denied_io(current.metadata())?;
    let locked = denied_io(dir.metadata())?;
    if (now.dev(), now.ino()) != (locked.dev(), locked.ino()) {
        return Err(Error::Busy);
    }
    Ok(SamplingGuard {
        _directory: Some(dir),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn setup() -> (tempfile::TempDir, u32) {
        let root = tempfile::tempdir().unwrap();
        fs::set_permissions(root.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let uid = root.path().metadata().unwrap().uid();
        (root, uid)
    }

    #[test]
    fn health_exclusion_is_bounded_and_released_on_every_exit() {
        let (root, uid) = setup();
        let health = root.path().join("health");
        fs::create_dir(&health).unwrap();
        fs::set_permissions(&health, fs::Permissions::from_mode(0o755)).unwrap();
        let sampler = File::open(&health).unwrap();
        let window = || acquire_in(root.path(), uid, Duration::ZERO);
        sampler.try_lock_exclusive().unwrap();
        assert!(matches!(window(), Err(Error::Busy)));
        FileExt::unlock(&sampler).unwrap();
        let one = window().unwrap();
        let two = window().unwrap();
        assert!(sampler.try_lock_exclusive().is_err());
        drop(two);
        assert!(sampler.try_lock_exclusive().is_err());
        drop(one);
        sampler.try_lock_exclusive().unwrap();
    }

    #[test]
    fn missing_sampler_is_optional_but_unsafe_paths_are_rejected() {
        let (root, uid) = setup();
        let health = root.path().join("health");
        let window = || acquire_in(root.path(), uid, Duration::ZERO);
        assert!(window().unwrap()._directory.is_none());
        assert!(!health.exists());
        symlink(root.path(), &health).unwrap();
        assert!(matches!(window(), Err(Error::Denied)));
        fs::remove_file(&health).unwrap();
        fs::create_dir(&health).unwrap();
        fs::set_permissions(&health, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(matches!(window(), Err(Error::Denied)));
        fs::set_permissions(&health, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            acquire_in(root.path(), uid + 1, Duration::ZERO),
            Err(Error::Denied)
        ));
        let link = root.path().join("link");
        symlink(root.path(), &link).unwrap();
        assert!(matches!(
            acquire_in(&link, uid, Duration::ZERO),
            Err(Error::Denied)
        ));
    }
}
