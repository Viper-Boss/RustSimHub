// SPDX-License-Identifier: AGPL-3.0-only
//! One encrypted file with a stopped device's identity, business data and
//! settings, all from the same moment.
//!
//! Left out on purpose, and reported by `export`: forwarding history and waiting
//! deliveries (they could be sent twice), NAS and AirSim pairings and every
//! other client grant (a restore never revives access), the saved SIM PIN,
//! Wi-Fi passwords and the web certificate (they belong to that one device).
use crate::{decrypt, encrypt, pin_from_seed, private_key, recipient};
use rustsimhub_auth::{
    lock_private_directory, publish_private_directory, read_private, write_private_new, Error,
    Identity, Result,
};
use rustsimhub_forwarder::Binding;
use rustsimhub_storage::{Counts, Frozen, Store};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"RSHDEV01";
const FORMAT: u32 = 1;
const MAX_MANIFEST: usize = 16 * 1024;
/// The business database is capped at 32 MiB by its own page limit.
const MAX_DATABASE: usize = 40 * 1024 * 1024;
const MAX_BUNDLE: usize = MAX_DATABASE + 8 * 1024 * 1024;
const DATABASE: &str = "store.sqlite3";
const SEED: &str = "identity.seed";
const FORWARDING: &str = "forwarding.json";
/// Settings kept beside the database, with the size each reader accepts.
const SETTINGS: [(&str, usize); 3] = [
    ("indicator-read.json", 4 * 1024 * 1024),
    ("prepaid-activation.json", 262_144),
    ("display-numbers.json", 8192),
];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    bytes: usize,
    sha256: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u32,
    device: String,
    realm: String,
    counts: Counts,
    entries: Vec<Entry>,
}
/// What a backup holds. Counts only, never content.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    pub counts: Counts,
    pub contents: Vec<String>,
    pub forwarding_included: bool,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn failed<E>(_: E) -> Error {
    Error::Io
}
fn exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Error::Io),
    }
}

/// A private working directory beside the output. It is removed on every path.
struct Work(PathBuf);
impl Work {
    fn beside(target: &Path) -> Result<Self> {
        let parent = target.parent().ok_or(Error::InvalidInput)?;
        let name = target.file_name().ok_or(Error::InvalidInput)?;
        let path = parent.join(format!(".{}.pending", name.to_string_lossy()));
        // A leftover from a power cut is not ours to judge; the person removes it.
        private_dir(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn private_dir(path: &Path) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(path)
        .map_err(failed)
}

/// Export a device whose Core is stopped. The source is not changed.
pub fn export(state: &Path, identity: &Path, public: &Path, output: &Path) -> Result<Report> {
    let to = recipient(public)?;
    if exists(output)? {
        return Err(Error::Forbidden);
    }
    // Holding the writer lock keeps Core stopped until every file was read.
    let frozen = Frozen::open(state)?;
    let seed = read_private(&identity.join(SEED), 72)?;
    let pin = pin_from_seed(&seed)?;
    if Identity::load(identity)?.public_key() != pin || frozen.identity()? != Some(pin) {
        return Err(Error::CorruptIdentity);
    }
    let _output = lock_private_directory(output.parent().ok_or(Error::InvalidInput)?)?;
    let work = Work::beside(output)?;
    frozen.backup(&work.0)?;
    let database = read_private(&work.0.join("backup.sqlite3"), MAX_DATABASE)?;
    drop(work);

    let realm = frozen.realm()?;
    let mut files = vec![(SEED, seed), (DATABASE, database)];
    for (name, limit) in SETTINGS {
        if exists(&state.join(name))? {
            let raw = read_private(&state.join(name), limit)?;
            // A damaged setting must not be found out only when it is needed.
            serde_json::from_slice::<serde::de::IgnoredAny>(&raw)
                .map_err(|_| Error::InvalidInput)?;
            files.push((name, raw));
        }
    }
    let forwarding = rustsimhub_forwarder::export_configuration(&state.join("forwarding"))
        .map_err(|_| Error::InvalidInput)?;
    let mut forwarding_included = false;
    if let Some((binding, bytes)) = forwarding {
        // Settings made under an earlier owner or database are already unusable.
        let current = frozen.principal(binding.owner_key)?;
        if binding.device_key == pin
            && binding.realm == realm
            && current.is_some_and(|p| p.active && p.generation == binding.owner_generation)
        {
            files.push((FORWARDING, bytes));
            forwarding_included = true;
        }
    }
    let manifest = Manifest {
        format: FORMAT,
        device: hex(&pin),
        realm,
        counts: frozen.counts()?,
        entries: files
            .iter()
            .map(|(name, raw)| Entry {
                name: (*name).into(),
                bytes: raw.len(),
                sha256: hex(&Sha256::digest(raw.as_slice())),
            })
            .collect(),
    };
    let header = serde_json::to_vec(&manifest).map_err(failed)?;
    let total = 12 + header.len() + files.iter().map(|(_, raw)| raw.len()).sum::<usize>();
    if header.len() > MAX_MANIFEST || total > MAX_BUNDLE {
        return Err(Error::InvalidInput);
    }
    let mut plain = Zeroizing::new(Vec::with_capacity(total));
    plain.extend_from_slice(MAGIC);
    plain.extend_from_slice(&(header.len() as u32).to_be_bytes());
    plain.extend_from_slice(&header);
    for (_, raw) in &files {
        plain.extend_from_slice(raw);
    }
    write_private_new(output, &encrypt(&to, &plain)?)?;
    drop(frozen);
    Ok(Report {
        counts: manifest.counts,
        contents: files.iter().map(|(name, _)| (*name).into()).collect(),
        forwarding_included,
    })
}

struct Bundle {
    plain: Zeroizing<Vec<u8>>,
    manifest: Manifest,
    offset: usize,
}
impl Bundle {
    fn open(key: &Path, backup: &Path, pin: [u8; 32]) -> Result<Self> {
        let key = private_key(key)?;
        // age adds 16 bytes for each 64 KiB and a short header.
        let encrypted = read_private(backup, MAX_BUNDLE + MAX_BUNDLE / 2048 + 8192)?;
        let plain = decrypt(&key, &encrypted, MAX_BUNDLE)?;
        if plain.len() < 12 || &plain[..8] != MAGIC {
            return Err(Error::InvalidInput);
        }
        let length = u32::from_be_bytes(plain[8..12].try_into().map_err(failed)?) as usize;
        if length > MAX_MANIFEST || plain.len() < 12 + length {
            return Err(Error::InvalidInput);
        }
        let manifest: Manifest =
            serde_json::from_slice(&plain[12..12 + length]).map_err(|_| Error::InvalidInput)?;
        if manifest.format != FORMAT || manifest.device != hex(&pin) {
            return Err(Error::Forbidden);
        }
        let bundle = Self {
            offset: 12 + length,
            plain,
            manifest,
        };
        // Every entry is known, listed once, whole and unchanged; nothing follows.
        let mut end = bundle.offset;
        let mut seen = Vec::new();
        for entry in &bundle.manifest.entries {
            let known = [SEED, DATABASE, FORWARDING]
                .into_iter()
                .chain(SETTINGS.map(|(name, _)| name))
                .any(|name| name == entry.name);
            if !known || seen.contains(&&entry.name) || entry.bytes > bundle.plain.len() - end {
                return Err(Error::InvalidInput);
            }
            seen.push(&entry.name);
            let raw = &bundle.plain[end..end + entry.bytes];
            if hex(&Sha256::digest(raw)) != entry.sha256 {
                return Err(Error::InvalidInput);
            }
            end += entry.bytes;
        }
        if end != bundle.plain.len()
            || pin_from_seed(bundle.entry(SEED).ok_or(Error::InvalidInput)?)? != pin
        {
            return Err(Error::InvalidInput);
        }
        Ok(bundle)
    }
    fn entry(&self, name: &str) -> Option<&[u8]> {
        let mut at = self.offset;
        for entry in &self.manifest.entries {
            if entry.name == name {
                return self.plain.get(at..at + entry.bytes);
            }
            at += entry.bytes;
        }
        None
    }
    /// Builds a complete `state` and `identity` below `root` and compares them
    /// with the backup.
    fn build(&self, pin: [u8; 32], root: &Path) -> Result<Report> {
        let (source, state, identity) = (
            root.join("source"),
            root.join("state"),
            root.join("identity"),
        );
        for path in [&source, &state, &identity] {
            private_dir(path)?;
        }
        write_private_new(
            &source.join("backup.sqlite3"),
            self.entry(DATABASE).ok_or(Error::InvalidInput)?,
        )?;
        write_private_new(
            &identity.join(SEED),
            self.entry(SEED).ok_or(Error::InvalidInput)?,
        )?;
        write_private_new(&identity.join(".identity.lock"), b"")?;
        if Identity::load(&identity)?.public_key() != pin {
            return Err(Error::CorruptIdentity);
        }
        {
            // The snapshot itself must be the one the manifest describes, and
            // belong to this identity, before the restore rewrites its realm.
            fs::rename(source.join("backup.sqlite3"), source.join(DATABASE)).map_err(failed)?;
            let snapshot = Frozen::open(&source)?;
            if snapshot.identity()? != Some(pin)
                || snapshot.realm()? != self.manifest.realm
                || snapshot.counts()? != self.manifest.counts
            {
                return Err(Error::InvalidInput);
            }
        }
        fs::rename(source.join(DATABASE), source.join("backup.sqlite3")).map_err(failed)?;
        let store = Store::restore(&source, &state)?;
        let handle = store.handle();
        if handle.counts()? != self.manifest.counts {
            return Err(Error::Io);
        }
        for (name, limit) in SETTINGS {
            if let Some(raw) = self.entry(name) {
                if raw.len() > limit {
                    return Err(Error::InvalidInput);
                }
                write_private_new(&state.join(name), raw)?;
            }
        }
        let forwarding = self.entry(FORWARDING);
        if let Some(raw) = forwarding {
            let old =
                rustsimhub_forwarder::exported_binding(raw).map_err(|_| Error::InvalidInput)?;
            let owner = handle.principal(old.owner_key)?.ok_or(Error::Forbidden)?;
            let head = handle.inbox_event_head()?;
            let binding = Binding {
                realm: head.db_epoch.clone(),
                // The restore switched every account off. Recovering this owner
                // is the next step on the generation, and nobody else matches.
                owner_generation: owner.generation + 1,
                ..old
            };
            let directory = state.join("forwarding");
            private_dir(&directory)?;
            rustsimhub_forwarder::import_configuration(&directory, raw, binding, head)
                .map_err(|_| Error::InvalidInput)?;
        }
        drop(store);
        fs::remove_dir_all(&source).map_err(failed)?;
        Ok(Report {
            counts: self.manifest.counts,
            contents: self
                .manifest
                .entries
                .iter()
                .map(|e| e.name.clone())
                .collect(),
            forwarding_included: forwarding.is_some(),
        })
    }
}

/// Create `destination` with `state` and `identity`. It must not exist yet. It
/// appears only when everything was checked, so a failure leaves nothing behind.
pub fn import(key: &Path, backup: &Path, pin: [u8; 32], destination: &Path) -> Result<Report> {
    if !destination.is_absolute() || exists(destination)? {
        return Err(Error::Forbidden);
    }
    let bundle = Bundle::open(key, backup, pin)?;
    let _parent = lock_private_directory(destination.parent().ok_or(Error::InvalidInput)?)?;
    let work = Work::beside(destination)?;
    let report = bundle.build(pin, &work.0)?;
    publish_private_directory(&work.0, destination)?;
    Ok(report)
}
/// A full trial restore beside the backup, removed again afterwards.
pub fn verify(key: &Path, backup: &Path, pin: [u8; 32]) -> Result<Report> {
    let bundle = Bundle::open(key, backup, pin)?;
    let _parent = lock_private_directory(backup.parent().ok_or(Error::InvalidInput)?)?;
    let work = Work::beside(backup)?;
    bundle.build(pin, &work.0)
}

#[cfg(test)]
#[path = "device_tests.rs"]
mod tests;
