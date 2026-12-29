// SPDX-License-Identifier: AGPL-3.0-only
//! The local owner's device label belongs to a stick, not to its address or SIM.
//! Public status, advertisements and forwarded diagnostics never include it.
use rustsimhub_auth::{
    lock_private_directory, read_private, write_private_new, Auth, Error, Result,
};
use rustsimhub_wire::{AuthCommand, DeviceBadge};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    path::Path,
    sync::{Mutex, MutexGuard},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    device: [u8; 32],
    revision: String,
    badge: DeviceBadge,
}

impl Record {
    fn empty(device: [u8; 32]) -> Self {
        Self {
            device,
            revision: "0".repeat(32),
            badge: DeviceBadge {
                name: String::new(),
                color: "auto".into(),
            },
        }
    }

    fn read(path: &Path, device: [u8; 32]) -> Result<Self> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::empty(device)),
            Ok(meta) if meta.is_file() => {}
            _ => return Err(Error::Storage),
        }
        let record: Self =
            serde_json::from_slice(&read_private(path, 1024)?).map_err(|_| Error::Storage)?;
        if !record.badge.valid() || !DeviceBadge::valid_revision(&record.revision) {
            return Err(Error::Storage);
        }
        // A transplanted data directory must not label the wrong device.
        if record.device != device {
            return Ok(Self::empty(device));
        }
        Ok(record)
    }

    fn response(&self, outcome: &str) -> Value {
        json!({"outcome":outcome, "badge":self.badge, "revision":self.revision})
    }
}

fn owner<'a>(auth: &'a Mutex<Auth>, token: &str) -> Result<MutexGuard<'a, Auth>> {
    let mut guard = auth.try_lock().map_err(|_| Error::Busy)?;
    guard.owner_session(token)?;
    Ok(guard)
}

pub(crate) fn dispatch(auth: &Mutex<Auth>, dir: &Path, command: AuthCommand) -> Result<Value> {
    let (token, change) = match command {
        AuthCommand::DeviceBadgeStatus { token } => (token, None),
        AuthCommand::SetDeviceBadge {
            token,
            revision,
            badge,
        } if badge.valid() && DeviceBadge::valid_revision(&revision) => {
            (token, Some((revision, badge)))
        }
        _ => return Err(Error::InvalidInput),
    };
    let device = owner(auth, &token)?.public_key();
    let path = dir.join("device-badge.json");
    let Some((revision, badge)) = change else {
        let record = Record::read(&path, device)?;
        if owner(auth, &token)?.public_key() != device {
            return Err(Error::Forbidden);
        }
        return Ok(record.response("current"));
    };
    // Serialize comparison and replacement across processes. Keep the auth
    // lock off the flash I/O path, reacquiring it only to publish the file.
    let directory = lock_private_directory(dir)?;
    let current = Record::read(&path, device)?;
    if revision != current.revision || badge == current.badge {
        if owner(auth, &token)?.public_key() != device {
            return Err(Error::Forbidden);
        }
        return Ok(current.response(if revision != current.revision {
            "stale"
        } else {
            "unchanged"
        }));
    }
    let mut version = [0_u8; 16];
    getrandom::fill(&mut version).map_err(|_| Error::Entropy)?;
    let next = Record {
        device,
        revision: format!("{:032x}", u128::from_be_bytes(version)),
        badge,
    };
    let temporary = path.with_extension("pending");
    match fs::remove_file(&temporary) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(Error::Io),
    }
    let publish = || {
        let bytes = serde_json::to_vec(&next).map_err(|_| Error::Storage)?;
        write_private_new(&temporary, &bytes)?;
        let guard = owner(auth, &token)?;
        if guard.public_key() != device {
            return Err(Error::Forbidden);
        }
        fs::rename(&temporary, &path).map_err(|_| Error::Io)
    };
    if let Err(error) = publish() {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    directory.sync_all().map_err(|_| Error::Io)?;
    Ok(next.response("saved"))
}
