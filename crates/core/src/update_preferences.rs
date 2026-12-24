// SPDX-License-Identifier: AGPL-3.0-only
//! The owner's choice of how update packages are downloaded. Edge has no
//! writable state of its own, so Core keeps this small file for it.
use rustsimhub_auth::Auth;
use rustsimhub_wire::UpdateSettings;
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::Mutex,
};

pub(crate) const FILE: &str = "update-preferences.json";

fn load(path: &Path) -> io::Result<UpdateSettings> {
    let mut text = Vec::new();
    match fs::File::open(path) {
        Ok(file) => file.take(1024).read_to_end(&mut text)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(UpdateSettings::default())
        }
        Err(error) => return Err(error),
    };
    serde_json::from_slice(&text).map_err(io::Error::other)
}

fn save(path: &Path, settings: UpdateSettings) -> io::Result<()> {
    let next = path.with_extension("next");
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&next)?;
    file.write_all(&serde_json::to_vec(&settings)?)?;
    file.sync_all()?;
    fs::rename(&next, path)?;
    fs::File::open(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?.sync_all()
}

pub(crate) fn handle(
    path: Option<&Path>,
    auth: &Mutex<Auth>,
    token: Option<String>,
    set: Option<UpdateSettings>,
) -> Result<Value, &'static str> {
    static WRITING: Mutex<()> = Mutex::new(());
    let path = path.ok_or("unsupported")?;
    match (&token, set) {
        (Some(token), _) => {
            crate::update_upload::owner(auth, token, false)?;
        }
        (None, Some(_)) => return Err("denied"),
        (None, None) => {}
    }
    if let Some(settings) = set {
        let _writing = WRITING.try_lock().map_err(|_| "busy")?;
        save(path, settings).map_err(|_| "preferences_unavailable")?;
    }
    // A damaged file must not silently turn sharing back on.
    let settings = load(path).map_err(|_| "preferences_unavailable")?;
    Ok(json!({"update_preferences":settings}))
}
