// SPDX-License-Identifier: AGPL-3.0-only
//! Root-owned application slots. Data and firmware partitions are outside this namespace.
use crate::{
    application_files, hex_digest, manifest_hash, verify, verify_payload, Error, Manifest,
    MAX_MANIFEST, MAX_PAYLOAD,
};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
pub mod inspection;
mod retention;
mod scope;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Version {
    hash: String,
    epoch: u64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    format: u16,
    key_sha256: String,
    floor: u64,
    confirmed: Option<Version>,
    candidate: Option<Version>,
    attempted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    history: Vec<Version>,
}
impl State {
    fn valid(&self) -> bool {
        self.format == 1
            && hex_digest(&self.key_sha256)
            && [&self.confirmed, &self.candidate]
                .into_iter()
                .flatten()
                .chain(&self.history)
                .all(|v| hex_digest(&v.hash) && v.epoch > 0 && v.epoch <= self.floor)
            && (!self.attempted || self.candidate.is_some())
            && self.valid_history()
    }
}
fn dir(path: &Path) -> Result<(), Error> {
    dir_owned_by(path, rustix::process::geteuid().as_raw())
}
fn dir_owned_by(path: &Path, uid: u32) -> Result<(), Error> {
    let m = fs::symlink_metadata(path).map_err(|_| Error::Io)?;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
        return Err(Error::Denied);
    }
    Ok(())
}
fn metadata(f: &File) -> Result<(), Error> {
    metadata_owned_by(f, rustix::process::geteuid().as_raw()).map(|_| ())
}
fn metadata_owned_by(f: &File, uid: u32) -> Result<fs::Metadata, Error> {
    let m = f.metadata().map_err(|_| Error::Io)?;
    if !m.is_file() || m.uid() != uid || m.mode() & 0o022 != 0 || m.nlink() != 1 {
        return Err(Error::Denied);
    }
    Ok(m)
}
pub fn read_checked(path: &Path, limit: usize) -> Result<Vec<u8>, Error> {
    read_checked_owned_by(path, limit, rustix::process::geteuid().as_raw())
}
/// Read the product release key as an unprivileged verifier. The signed
/// updater remains the only process allowed to change application slots.
pub fn read_root_release_key() -> Result<[u8; 32], Error> {
    read_checked_owned_by(Path::new("/usr/share/rustsimhub/release.public"), 32, 0)?
        .try_into()
        .map_err(|_| Error::Invalid)
}
fn read_checked_owned_by(path: &Path, limit: usize, uid: u32) -> Result<Vec<u8>, Error> {
    read_checked_with_handle(path, limit, uid).map(|(_, bytes)| bytes)
}

fn read_checked_with_handle(path: &Path, limit: usize, uid: u32) -> Result<(File, Vec<u8>), Error> {
    dir_owned_by(path.parent().ok_or(Error::Denied)?, uid)?;
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc_flags())
        .open(path)
        .map_err(|_| Error::Io)?;
    if metadata_owned_by(&f, uid)?.len() > limit as u64 {
        return Err(Error::Invalid);
    }
    let mut b = Vec::new();
    (&f).take(limit as u64 + 1)
        .read_to_end(&mut b)
        .map_err(|_| Error::Io)?;
    if b.len() > limit {
        return Err(Error::Invalid);
    }
    Ok((f, b))
}
fn libc_flags() -> i32 {
    (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32
}
pub fn write_new(path: &Path, bytes: &[u8], executable: bool) -> Result<(), Error> {
    dir(path.parent().ok_or(Error::Denied)?)?;
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(if executable { 0o755 } else { 0o600 })
        .custom_flags(libc_flags())
        .open(path)
        .map_err(|_| Error::Io)?;
    f.write_all(bytes)
        .and_then(|_| f.sync_all())
        .map_err(|_| Error::Io)?;
    Ok(())
}
fn sync_dir(path: &Path) -> Result<(), Error> {
    dir(path)?;
    File::open(path)
        .and_then(|f| f.sync_all())
        .map_err(|_| Error::Io)
}
/// Manifest, signature and payloads exactly as signed.
pub(crate) type SignedGroup = (Vec<u8>, Vec<u8>, Vec<Vec<u8>>);
pub struct Store {
    root: PathBuf,
    key: [u8; 32],
    schema: u32,
    state: State,
    _lock: StoreLock,
}
struct StoreLock(File);
impl Drop for StoreLock {
    fn drop(&mut self) {
        // A dup/fork-inherited description must not outlive the Store's
        // exclusive ownership after its synchronous file operations finish.
        let _ = FileExt::unlock(&self.0);
    }
}
impl Store {
    pub fn open(root: &Path, key: [u8; 32], schema: u32) -> Result<Self, Error> {
        Self::open_internal(root, key, schema, true)
    }

    pub(crate) fn open_stable(root: &Path, key: [u8; 32], schema: u32) -> Result<Self, Error> {
        Self::open_internal(root, key, schema, false)
    }

    fn open_internal(
        root: &Path,
        key: [u8; 32],
        schema: u32,
        recover: bool,
    ) -> Result<Self, Error> {
        if !root.is_absolute() {
            return Err(Error::Denied);
        }
        dir(root)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(recover)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc_flags())
            .open(root.join(".update.lock"))
            .map_err(|_| Error::Io)?;
        metadata(&lock)?;
        lock.try_lock_exclusive().map_err(|_| Error::Busy)?;
        let lock = StoreLock(lock);
        let versions = root.join("versions");
        match fs::symlink_metadata(&versions) {
            Ok(_) => dir(&versions)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && recover => {
                fs::create_dir(&versions).map_err(|_| Error::Io)?;
                fs::set_permissions(&versions, fs::Permissions::from_mode(0o700))
                    .map_err(|_| Error::Io)?;
                sync_dir(root)?;
            }
            _ => return Err(Error::Io),
        }
        let mut state_present = true;
        let mut state = match fs::symlink_metadata(root.join("state.json")) {
            Ok(_) => parse_state(&read_checked(&root.join("state.json"), 8192)?)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && recover => {
                state_present = false;
                State {
                    format: 1,
                    key_sha256: manifest_hash(&key),
                    ..State::default()
                }
            }
            _ => return Err(Error::Io),
        };
        let next = root.join("state.next");
        let pending = match fs::symlink_metadata(&next) {
            Ok(_) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(_) => return Err(Error::Io),
        };
        if pending {
            if !recover {
                return Err(Error::Busy);
            }
            let bytes = read_checked(&next, 8192)?;
            match parse_state(&bytes) {
                Ok(candidate)
                    if candidate.floor >= state.floor
                        && candidate.key_sha256 == state.key_sha256 =>
                {
                    fs::rename(&next, root.join("state.json")).map_err(|_| Error::Io)?;
                    sync_dir(root)?;
                    state = candidate;
                    state_present = true;
                }
                _ => {
                    fs::remove_file(&next).map_err(|_| Error::Io)?;
                    sync_dir(root)?;
                }
            }
        }
        if state.key_sha256 != manifest_hash(&key) {
            return Err(Error::Denied);
        }
        // Lost state must not silently reset an existing installation's epoch floor.
        // A complete state.next above may recover an interrupted first publication.
        if !state_present
            && fs::read_dir(&versions)
                .map_err(|_| Error::Io)?
                .next()
                .is_some()
        {
            return Err(Error::Denied);
        }
        Ok(Self {
            root: root.to_path_buf(),
            key,
            schema,
            state,
            _lock: lock,
        })
    }
    fn persist(&mut self) -> Result<(), Error> {
        if !self.state.valid() {
            return Err(Error::Invalid);
        }
        write_new(
            &self.root.join("state.next"),
            &serde_json::to_vec(&self.state).map_err(|_| Error::Invalid)?,
            false,
        )?;
        sync_dir(&self.root)?;
        fs::rename(self.root.join("state.next"), self.root.join("state.json"))
            .map_err(|_| Error::Io)?;
        sync_dir(&self.root)
    }
    pub(crate) fn revalidate_product_state(&self) -> Result<(), Error> {
        self.revalidate_product_lock()?;
        if read_checked(&self.root.join("state.json"), 8192)?
            != serde_json::to_vec(&self.state).map_err(|_| Error::Invalid)?
        {
            return Err(Error::Integrity);
        }
        Ok(())
    }
    pub(crate) fn revalidate_product_lock(&self) -> Result<(), Error> {
        let fd = self._lock.0.metadata().map_err(|_| Error::Io)?;
        let named = fs::symlink_metadata(self.root.join(".update.lock")).map_err(|_| Error::Io)?;
        if !named.is_file()
            || fd.dev() != named.dev()
            || fd.ino() != named.ino()
            || named.nlink() != 1
            || named.uid() != 0
            || named.mode() & 0o7777 != 0o600
        {
            return Err(Error::Busy);
        }
        Ok(())
    }
    pub(crate) fn stage_product(
        &mut self,
        snapshot: &crate::admission::MaintenanceSnapshot,
        manifest: &[u8],
        signature: &[u8],
        payloads: &[Vec<u8>],
    ) -> Result<(), Error> {
        snapshot.revalidate()?;
        let schema = serde_json::to_value(snapshot.report()).map_err(|_| Error::Invalid)?
            ["business_schema"]
            .as_u64()
            .and_then(|s| u32::try_from(s).ok())
            .ok_or(Error::Schema)?;
        if !matches!(schema, 6 | 7 | 9) {
            return Err(Error::Schema);
        }
        let baseline = self.admission_baseline()?;
        verify(&baseline.0, &baseline.1, &self.key, schema, 0)?;
        let parsed = verify(manifest, signature, &self.key, schema, self.floor())?;
        verify_payload(&parsed, payloads)?;
        self.revalidate_product_lock()?;
        self.schema = schema;
        self.stage(manifest, signature, payloads).map(|_| ())
    }
    pub fn floor(&self) -> u64 {
        self.state.floor
    }
    /// The trust this store was installed with (bound by `key_sha256` at open).
    pub(crate) fn trusted_key(&self) -> (&[u8; 32], u32) {
        (&self.key, self.schema)
    }
    /// Exact signed bytes of the confirmed group. With no candidate pending it
    /// is both the running role and the fallback role of a new candidate.
    pub(crate) fn admission_baseline(&self) -> Result<SignedGroup, Error> {
        if self.state.candidate.is_some() {
            return Err(Error::Busy);
        }
        self.product_baseline()
    }
    pub(crate) fn product_baseline(&self) -> Result<SignedGroup, Error> {
        let v = self.state.confirmed.as_ref().ok_or(Error::Denied)?;
        let path = self.verify_version(v)?;
        let manifest = read_checked(&path.join("manifest.json"), MAX_MANIFEST)?;
        let signature = read_checked(&path.join("manifest.sig"), 64)?;
        if manifest_hash(&manifest) != v.hash {
            return Err(Error::Integrity);
        }
        let m = verify(&manifest, &signature, &self.key, self.schema, 0)?;
        let payloads = load_payloads(&path, &m)?;
        verify_payload(&m, &payloads)?;
        Ok((manifest, signature, payloads))
    }
    pub(crate) fn product_activation_pending(&self) -> bool {
        self.state.candidate.is_some() && !self.state.attempted
    }
    pub(crate) fn product_pending(&self) -> Option<&str> {
        self.state.candidate.as_ref().map(|v| v.hash.as_str())
    }
    pub(crate) fn activate_product(&mut self, expected: &str) -> Result<PathBuf, Error> {
        if self.state.attempted || self.product_pending() != Some(expected) {
            return Err(Error::Denied);
        }
        self.select_runtime(
            Path::new("/run/rustsimhub-app"),
            Path::new("/opt/rustsimhub/versions"),
        )
    }
    /// Select once for the whole boot group. The versions bind must name the
    /// same directory on the root filesystem; the ledger stays on persistent state.
    pub fn check_runtime_paths(&self, runtime: &Path, payload_root: &Path) -> Result<(), Error> {
        if !runtime.is_absolute() || !payload_root.is_absolute() {
            return Err(Error::Denied);
        }
        dir(runtime)?;
        dir(payload_root)?;
        let alias = fs::symlink_metadata(self.root.join("versions")).map_err(|_| Error::Io)?;
        let physical = fs::symlink_metadata(payload_root).map_err(|_| Error::Io)?;
        if alias.dev() != physical.dev() || alias.ino() != physical.ino() {
            return Err(Error::Denied);
        }
        for name in ["selected", "selected.next"] {
            let path = runtime.join(name);
            match fs::symlink_metadata(&path) {
                Ok(m) => {
                    if !m.file_type().is_symlink() || m.uid() != rustix::process::geteuid().as_raw()
                    {
                        return Err(Error::Denied);
                    }
                    let target = fs::read_link(&path).map_err(|_| Error::Io)?;
                    if target.parent() != Some(payload_root)
                        || !target
                            .file_name()
                            .and_then(|s| s.to_str())
                            .is_some_and(hex_digest)
                    {
                        return Err(Error::Denied);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(Error::Io),
            }
        }
        Ok(())
    }
    pub fn select_runtime(
        &mut self,
        runtime: &Path,
        payload_root: &Path,
    ) -> Result<PathBuf, Error> {
        use std::os::unix::fs::symlink;
        self.check_runtime_paths(runtime, payload_root)?;
        let selected = self.choose()?;
        let hash = selected.file_name().ok_or(Error::Invalid)?;
        let (manifest_file, manifest) = read_checked_with_handle(
            &selected.join("manifest.json"),
            MAX_MANIFEST,
            rustix::process::geteuid().as_raw(),
        )?;
        let (signature_file, signature) = read_checked_with_handle(
            &selected.join("manifest.sig"),
            64,
            rustix::process::geteuid().as_raw(),
        )?;
        let m = verify(&manifest, &signature, &self.key, self.schema, 0)?;
        for name in application_files(m.format)? {
            let path = selected.join(name);
            fs::set_permissions(
                &path,
                fs::Permissions::from_mode(if *name == "Opus-COPYING.txt" {
                    0o444
                } else {
                    0o555
                }),
            )
            .map_err(|_| Error::Io)?;
            File::open(path)
                .and_then(|f| f.sync_all())
                .map_err(|_| Error::Io)?;
        }
        // The unprivileged Edge reads both files through a read-only bind
        // to verify the running board and epoch. Publish only the verified
        // public bytes, using the very same descriptors we just checked.
        for file in [manifest_file, signature_file] {
            file.set_permissions(fs::Permissions::from_mode(0o444))
                .and_then(|_| file.sync_all())
                .map_err(|_| Error::Io)?;
        }
        fs::set_permissions(&selected, fs::Permissions::from_mode(0o755)).map_err(|_| Error::Io)?;
        sync_dir(&selected)?;
        let destination = payload_root.join(hash);
        let next = runtime.join("selected.next");
        if fs::symlink_metadata(&next).is_ok() {
            fs::remove_file(&next).map_err(|_| Error::Io)?;
        }
        symlink(&destination, &next).map_err(|_| Error::Io)?;
        sync_dir(runtime)?;
        fs::rename(&next, runtime.join("selected")).map_err(|_| Error::Io)?;
        sync_dir(runtime)?;
        Ok(destination)
    }
    /// Explicit installer operation for a signed factory baseline, before business startup.
    /// It is not a health confirmation for an update. Never replaces an existing baseline,
    /// resets its epoch floor, or consumes a pending update's boot attempt.
    pub fn install_factory(
        &mut self,
        manifest: &[u8],
        signature: &[u8],
        payloads: &[Vec<u8>],
    ) -> Result<PathBuf, Error> {
        let m = verify(manifest, signature, &self.key, self.schema, 0)?;
        verify_payload(&m, payloads)?;
        if let Some(confirmed) = &self.state.confirmed {
            return self.verify_version(confirmed);
        }
        let hash = manifest_hash(manifest);
        if let Some(candidate) = &self.state.candidate {
            // Resume only the exact, fully published factory. A different package
            // cannot turn an unconfirmed first update into the factory baseline.
            if candidate.hash != hash || candidate.epoch != m.epoch || self.state.floor != m.epoch {
                return Err(Error::Denied);
            }
            self.verify_version(candidate)?;
        } else {
            if self.state.floor != 0 || self.state.attempted {
                return Err(Error::Denied);
            }
            self.stage(manifest, signature, payloads)?;
        }
        let factory = self.state.candidate.clone().ok_or(Error::Denied)?;
        let path = self.verify_version(&factory)?;
        self.state.confirmed = Some(factory);
        self.state.candidate = None;
        self.state.attempted = false;
        self.persist()?;
        Ok(path)
    }
    pub fn stage(
        &mut self,
        manifest: &[u8],
        signature: &[u8],
        payloads: &[Vec<u8>],
    ) -> Result<String, Error> {
        if self.state.candidate.is_some() {
            return Err(Error::Busy);
        }
        // Admission must retain a verified fallback under this updater's schema.
        // Refuse before writing payloads or advancing the epoch floor. Merely
        // replacing the updater cannot turn an incompatible old baseline into
        // a safe maintenance transition.
        if let Some(baseline) = &self.state.confirmed {
            self.verify_version(baseline)?;
        }
        let m = verify(
            manifest,
            signature,
            &self.key,
            self.schema,
            self.state.floor,
        )?;
        verify_payload(&m, payloads)?;
        let hash = manifest_hash(manifest);
        let target = self.root.join("versions").join(&hash);
        // Never overwrite an incomplete or previously present directory.
        fs::create_dir(&target).map_err(|_| Error::Io)?;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).map_err(|_| Error::Io)?;
        write_new(&target.join("manifest.json"), manifest, false)?;
        write_new(&target.join("manifest.sig"), signature, false)?;
        for (entry, payload) in m.files.iter().zip(payloads) {
            write_new(
                &target.join(&entry.name),
                payload,
                entry.name != "Opus-COPYING.txt",
            )?;
        }
        sync_dir(&target)?;
        sync_dir(&self.root.join("versions"))?;
        self.state.floor = m.epoch;
        self.state.candidate = Some(Version {
            hash: hash.clone(),
            epoch: m.epoch,
        });
        self.state.attempted = false;
        self.persist()?;
        Ok(hash)
    }
    fn verify_version(&self, v: &Version) -> Result<PathBuf, Error> {
        let path = self.root.join("versions").join(&v.hash);
        dir(&path)?;
        let manifest = read_checked(&path.join("manifest.json"), MAX_MANIFEST)?;
        if manifest_hash(&manifest) != v.hash {
            return Err(Error::Integrity);
        }
        let sig = read_checked(&path.join("manifest.sig"), 64)?;
        let m = verify(&manifest, &sig, &self.key, self.schema, 0)?;
        if m.epoch != v.epoch {
            return Err(Error::Integrity);
        }
        let expected: std::collections::HashSet<&str> = m
            .files
            .iter()
            .map(|e| e.name.as_str())
            .chain(["manifest.json", "manifest.sig"])
            .collect();
        let mut count = 0;
        for entry in fs::read_dir(&path).map_err(|_| Error::Io)? {
            let entry = entry.map_err(|_| Error::Io)?;
            if !entry
                .file_name()
                .to_str()
                .is_some_and(|name| expected.contains(name))
            {
                return Err(Error::Integrity);
            }
            count += 1;
        }
        if count != expected.len() {
            return Err(Error::Integrity);
        }
        let payloads = load_payloads(&path, &m)?;
        verify_payload(&m, &payloads)?;
        Ok(path)
    }
    /// Persist first-attempt BEFORE returning executable paths. A second start rolls back.
    pub fn choose(&mut self) -> Result<PathBuf, Error> {
        if let Some(v) = self.state.candidate.clone() {
            if !self.state.attempted {
                if let Ok(path) = self.verify_version(&v) {
                    self.state.attempted = true;
                    self.persist()?;
                    return Ok(path);
                }
            }
            self.state.candidate = None;
            self.state.attempted = false;
            self.persist()?;
            self.allow_reclaim([v]);
        }
        let v = self.state.confirmed.as_ref().ok_or(Error::Denied)?;
        match self.verify_version(v) {
            Ok(path) => Ok(path),
            Err(original) => self.select_retained()?.ok_or(original),
        }
    }
    pub(crate) fn confirmed_hash(&self) -> Result<&str, Error> {
        self.state
            .confirmed
            .as_ref()
            .map(|v| v.hash.as_str())
            .ok_or(Error::Denied)
    }

    /// Reject exactly one staged web trial without starting it or changing its
    /// rollback floor. The caller has bound the request to a durable receipt.
    pub(crate) fn reject_web_trial(
        &mut self,
        candidate: &str,
        baseline: &str,
        epoch: u64,
        verify_stopped: impl FnOnce() -> Result<(), Error>,
    ) -> Result<bool, Error> {
        let confirmed = self.state.confirmed.as_ref().ok_or(Error::Denied)?;
        if confirmed.hash != baseline || self.state.floor != epoch {
            return Err(Error::Denied);
        }
        match &self.state.candidate {
            Some(v) if v.hash == candidate && v.epoch == epoch => (),
            None if !self.state.attempted => {
                self.verify_version(confirmed)?;
                return Ok(false);
            }
            _ => return Err(Error::Denied),
        }
        self.verify_version(confirmed)?;
        verify_stopped()?;
        let rejected = self.state.candidate.take();
        self.state.attempted = false;
        self.persist()?;
        self.allow_reclaim(rejected);
        Ok(true)
    }

    /// Caller must have completed service/data health checks for this exact hash.
    pub fn confirm(&mut self, hash: &str) -> Result<(), Error> {
        let v = self.state.candidate.clone().ok_or(Error::Denied)?;
        if !self.state.attempted || hash != v.hash {
            return Err(Error::Denied);
        }
        self.verify_version(&v)?;
        let rotated = self.state.confirm_candidate(v);
        self.persist()?;
        self.allow_reclaim(rotated);
        Ok(())
    }
    pub fn status(&self) -> serde_json::Value {
        serde_json::json!({"format":1,"floor_epoch":self.state.floor,"confirmed":self.state.confirmed.as_ref().map(|v|&v.hash),"candidate":self.state.candidate.as_ref().map(|v|&v.hash),"candidate_attempted":self.state.attempted,"system_ota_supported":false})
    }
}
fn parse_state(bytes: &[u8]) -> Result<State, Error> {
    let s: State = serde_json::from_slice(bytes).map_err(|_| Error::Invalid)?;
    if !s.valid() {
        return Err(Error::Invalid);
    }
    Ok(s)
}
pub fn load_payloads(directory: &Path, m: &Manifest) -> Result<Vec<Vec<u8>>, Error> {
    let names = application_files(m.format)?;
    if m.files.len() != names.len() {
        return Err(Error::Invalid);
    }
    let mut total = 0u64;
    let mut payloads = Vec::new();
    for (e, name) in m.files.iter().zip(names) {
        if e.name != *name || e.bytes == 0 || e.bytes > MAX_PAYLOAD {
            return Err(Error::Invalid);
        }
        total = total.checked_add(e.bytes).ok_or(Error::Invalid)?;
        if total > MAX_PAYLOAD {
            return Err(Error::Invalid);
        }
        let bytes = read_checked(&directory.join(&e.name), e.bytes as usize)?;
        if bytes.len() as u64 != e.bytes {
            return Err(Error::Integrity);
        }
        payloads.push(bytes);
    }
    Ok(payloads)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::FILES;
    use ed25519_dalek::{Signer, SigningKey};
    fn package(epoch: u64) -> (Vec<u8>, [u8; 64], Vec<Vec<u8>>) {
        let (k, mut m, p) = crate::tests::fixture();
        m.epoch = epoch;
        let b = serde_json::to_vec(&m).unwrap();
        let s = k.sign(&crate::signing_bytes(&b).unwrap()).to_bytes();
        (b, s, p)
    }
    fn directory() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
        d
    }
    #[test]
    fn repeated_web_maintenance_keeps_the_current_and_two_verified_fallbacks() {
        let root = directory();
        let runtime = root.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        let versions = root.path().join("versions");
        let mut store = Store::open(root.path(), key(), 5).unwrap();
        let (m, s, p) = package(1);
        store.install_factory(&m, &s, &p).unwrap();
        for epoch in 2..=7 {
            let (m, s, p) = package(epoch);
            let candidate = store.stage(&m, &s, &p).unwrap();
            store.select_runtime(&runtime, &versions).unwrap();
            assert_eq!(
                store.prune_unreferenced_applications(&runtime, &versions),
                Err(Error::Busy)
            );
            store.confirm(&candidate).unwrap();
            assert_eq!(
                store
                    .prune_unreferenced_applications(&runtime, &versions)
                    .unwrap(),
                usize::from(epoch > 3)
            );
            assert_eq!(
                store
                    .prune_unreferenced_applications(&runtime, &versions)
                    .unwrap(),
                0
            );
            let kept = store.retention_status(&runtime, &versions).unwrap();
            assert_eq!(kept.current.epoch, epoch);
            assert_eq!(
                kept.backups.iter().map(|v| v.epoch).collect::<Vec<_>>(),
                (1..epoch).rev().take(2).collect::<Vec<_>>()
            );
            assert_eq!(
                fs::read_dir(&versions).unwrap().count(),
                epoch.min(3) as usize
            );
        }
    }
    #[test]
    fn confirmed_history_caps_at_two_and_never_prunes_live_or_pending_slots() {
        let root = directory();
        let runtime = root.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        let versions = root.path().join("versions");
        let mut store = Store::open(root.path(), key(), 5).unwrap();
        let (manifest, signature, payloads) = package(1);
        let first = store
            .install_factory(&manifest, &signature, &payloads)
            .unwrap();
        for epoch in 2..=4 {
            let (manifest, signature, payloads) = package(epoch);
            let candidate = store.stage(&manifest, &signature, &payloads).unwrap();
            store.select_runtime(&runtime, &versions).unwrap();
            assert_eq!(
                store.prune_unreferenced_applications(&runtime, &versions),
                Err(Error::Busy)
            );
            store.confirm(&candidate).unwrap();
        }
        let retained = store.retained_applications();
        assert_eq!(
            retained.iter().map(|item| item.0).collect::<Vec<_>>(),
            [3, 2]
        );
        assert_eq!(
            store
                .prune_unreferenced_applications(&runtime, &versions)
                .unwrap(),
            1
        );
        assert!(!first.exists());
        let live = store.confirmed_hash().unwrap().to_owned();
        assert_eq!(
            store.remove_retained_application(&runtime, &versions, 4, &live),
            Err(Error::Denied)
        );
        store
            .remove_retained_application(&runtime, &versions, 2, &retained[1].1)
            .unwrap();
        assert!(!versions.join(&retained[1].1).exists());
        drop(store);
        let store = Store::open(root.path(), key(), 5).unwrap();
        assert_eq!(store.retained_applications(), [retained[0].clone()]);
        assert_eq!(store.floor(), 4);
    }

    #[test]
    fn space_reclamation_stops_at_headroom_and_keeps_unknown_and_retained_slots() {
        let root = directory();
        let runtime = root.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        let versions = root.path().join("versions");
        let mut store = Store::open(root.path(), key(), 5).unwrap();
        let (manifest, signature, payloads) = package(1);
        let oldest = store
            .install_factory(&manifest, &signature, &payloads)
            .unwrap();
        let mut slots = Vec::new();
        for epoch in 2..=5 {
            let (manifest, signature, payloads) = package(epoch);
            let candidate = store.stage(&manifest, &signature, &payloads).unwrap();
            store.select_runtime(&runtime, &versions).unwrap();
            assert_eq!(store.reclaim_application_space(&runtime, &versions), Ok(0));
            store.confirm(&candidate).unwrap();
            slots.push(versions.join(candidate));
        }
        let foreign = versions.join("f".repeat(64));
        fs::create_dir(&foreign).unwrap();
        fs::write(foreign.join("notes"), b"keep").unwrap();
        assert_eq!(
            store.prune_applications_until(&runtime, &versions, || Ok(true)),
            Ok(0)
        );
        assert!(oldest.exists());
        assert_eq!(
            store.prune_applications_until(&runtime, &versions, || Ok(!oldest.exists())),
            Ok(1)
        );
        assert!(!oldest.exists());
        assert!(slots.iter().all(|path| path.is_dir()));
        assert!(foreign.join("notes").is_file());
        assert_eq!(store.floor(), 5);
        assert_eq!(store.retained_applications().len(), 2);
    }

    fn upgraded(root: &Path, runtime: &Path, last: u64) -> (Store, Vec<PathBuf>) {
        let versions = root.join("versions");
        let mut store = Store::open(root, key(), 5).unwrap();
        let (manifest, signature, payloads) = package(1);
        let mut slots = vec![store
            .install_factory(&manifest, &signature, &payloads)
            .unwrap()];
        for epoch in 2..=last {
            let (manifest, signature, payloads) = package(epoch);
            let candidate = store.stage(&manifest, &signature, &payloads).unwrap();
            store.select_runtime(runtime, &versions).unwrap();
            store.confirm(&candidate).unwrap();
            slots.push(versions.join(candidate));
        }
        (store, slots)
    }

    #[test]
    fn interrupted_removal_requires_scope_and_safe_contents() {
        let root = directory();
        let runtime = root.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        let versions = root.path().join("versions");
        let (store, slots) = upgraded(root.path(), &runtime, 4);
        let first = slots[0].file_name().unwrap().to_str().unwrap();
        let retired = versions.join(format!(".retired-{first}"));
        let foreign = versions.join(format!(".retired-{}", "f".repeat(64)));
        fs::create_dir(&foreign).unwrap();
        fs::write(foreign.join("manifest.json"), b"keep").unwrap();
        let sweep = || store.prune_unreferenced_applications(&runtime, &versions);
        fs::create_dir(&retired).unwrap();
        assert_eq!(sweep(), Ok(0));
        fs::remove_dir(&retired).unwrap();
        fs::rename(&slots[0], &retired).unwrap();
        let outside = foreign.join("manifest.json");
        let file = retired.join("manifest.sig");
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&outside, &file).unwrap();
        assert_eq!(sweep(), Ok(0));
        fs::remove_file(&file).unwrap();
        fs::hard_link(&outside, &file).unwrap();
        assert_eq!(sweep(), Ok(0));
        fs::remove_file(&file).unwrap();
        assert_eq!(sweep(), Ok(1));
        assert!(!retired.exists());
        assert_eq!(fs::read(outside).unwrap(), b"keep");
        assert!(slots[1..].iter().all(|path| path.is_dir()));
    }

    #[test]
    fn cold_boot_never_reclaims_outside_the_persistent_scope() {
        let root = directory();
        let runtime = root.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        let versions = root.path().join("versions");
        let (store, slots) = upgraded(root.path(), &runtime, 5);
        let status = store.cleanup_status(&runtime, &versions).unwrap();
        assert!(status.valid());
        let epochs = |list: &[rustsimhub_wire::UpdateSlot]| {
            list.iter()
                .map(|slot| slot.version.epoch)
                .collect::<Vec<_>>()
        };
        assert_eq!(epochs(&status.reclaimable), [1, 2]);
        assert!(status.unlisted.is_empty());
        let oldest = status.rotates_out.unwrap();
        assert_eq!(oldest.version.epoch, 3);
        assert!(oldest.bytes > 0);
        drop(store);

        // An older updater left no list, then a damaged one: nothing goes, even
        // on a device that never reaches the space target.
        let scope = root.path().join("reclaim.json");
        fs::remove_file(&scope).unwrap();
        for damaged in [false, true] {
            if damaged {
                write_new(&scope, b"{", false).unwrap();
            }
            let mut store = Store::open(root.path(), key(), 5).unwrap();
            store.select_runtime(&runtime, &versions).unwrap();
            assert_eq!(
                store.prune_applications_until(&runtime, &versions, || Ok(false)),
                Ok(0)
            );
            assert!(slots.iter().all(|slot| slot.is_dir()));
        }

        // The next upgrade approves only the backup it rotates out.
        let mut store = Store::open(root.path(), key(), 5).unwrap();
        let (manifest, signature, payloads) = package(6);
        let candidate = store.stage(&manifest, &signature, &payloads).unwrap();
        store.select_runtime(&runtime, &versions).unwrap();
        store.confirm(&candidate).unwrap();
        drop(store);
        let mut store = Store::open(root.path(), key(), 5).unwrap();
        store.select_runtime(&runtime, &versions).unwrap();
        let status = store.cleanup_status(&runtime, &versions).unwrap();
        assert_eq!(epochs(&status.reclaimable), [3]);
        assert_eq!(epochs(&status.unlisted), [1, 2]);
        assert_eq!(
            store.prune_applications_until(&runtime, &versions, || Ok(false)),
            Ok(1)
        );
        assert_eq!(
            slots.iter().map(|slot| slot.is_dir()).collect::<Vec<_>>(),
            [true, true, false, true, true]
        );
    }

    #[test]
    fn owner_removes_one_unlisted_slot_and_never_a_referenced_one() {
        let root = directory();
        let runtime = root.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        let versions = root.path().join("versions");
        let (store, slots) = upgraded(root.path(), &runtime, 4);
        fs::remove_file(root.path().join("reclaim.json")).unwrap();
        let status = store.cleanup_status(&runtime, &versions).unwrap();
        let target = status.unlisted[0].version.clone();
        assert_eq!(target.epoch, 1);
        let remove = |target: &rustsimhub_wire::UpdateBackup| {
            store.remove_unlisted_application(&runtime, &versions, target)
        };
        for referenced in [status.current, status.rotates_out.unwrap().version] {
            assert_eq!(remove(&referenced), Ok(false));
        }
        let mut wrong = target.clone();
        wrong.epoch = 2;
        assert_eq!(remove(&wrong), Err(Error::Integrity));
        assert!(slots.iter().all(|slot| slot.is_dir()));
        assert_eq!(remove(&target), Ok(true));
        assert_eq!(remove(&target), Ok(false));
        assert!(!slots[0].exists());
        assert!(slots[1..].iter().all(|slot| slot.is_dir()));
    }

    #[test]
    fn rejected_candidate_is_pruned_even_without_retained_backups() {
        let root = directory();
        let runtime = root.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        let versions = root.path().join("versions");
        let mut store = Store::open(root.path(), key(), 5).unwrap();
        let (manifest, signature, payloads) = package(1);
        store
            .install_factory(&manifest, &signature, &payloads)
            .unwrap();
        store.select_runtime(&runtime, &versions).unwrap();
        let baseline = store.confirmed_hash().unwrap().to_owned();
        assert!(store.retained_applications().is_empty());

        let (manifest, signature, payloads) = package(2);
        let candidate = store.stage(&manifest, &signature, &payloads).unwrap();
        let candidate_dir = versions.join(&candidate);
        assert!(candidate_dir.is_dir());
        assert!(store
            .reject_web_trial(&candidate, &baseline, 2, || Ok(()))
            .unwrap());

        let mut freed = false;
        assert_eq!(
            store
                .prune_applications_until(&runtime, &versions, || {
                    let done = freed;
                    freed = !candidate_dir.exists();
                    Ok(done)
                })
                .unwrap(),
            1
        );
        assert!(!candidate_dir.exists());
        assert!(versions.join(&baseline).is_dir());
        assert_eq!(store.floor(), 2);
    }

    #[test]
    fn retained_history_skips_a_bad_newer_backup_and_never_lowers_the_floor() {
        let root = directory();
        let runtime = root.path().join("runtime");
        fs::create_dir(&runtime).unwrap();
        let versions = root.path().join("versions");
        let mut store = Store::open(root.path(), key(), 5).unwrap();
        let (manifest, signature, payloads) = package(1);
        let first = store
            .install_factory(&manifest, &signature, &payloads)
            .unwrap();
        for epoch in 2..=3 {
            let (manifest, signature, payloads) = package(epoch);
            let candidate = store.stage(&manifest, &signature, &payloads).unwrap();
            store.select_runtime(&runtime, &versions).unwrap();
            store.confirm(&candidate).unwrap();
        }
        let next = versions.join(&store.retained_applications()[0].1);
        fs::remove_file(next.join("manifest.sig")).unwrap();
        assert!(store
            .recover_selected_application(&runtime, &versions)
            .unwrap());
        assert_eq!(store.select_runtime(&runtime, &versions).unwrap(), first);
        assert!(store.retained_applications().is_empty());
        assert_eq!(store.floor(), 3);
        let (manifest, signature, payloads) = package(3);
        assert_eq!(
            store.stage(&manifest, &signature, &payloads),
            Err(Error::Rollback)
        );
    }

    fn key() -> [u8; 32] {
        SigningKey::from_bytes(&[77; 32]).verifying_key().to_bytes()
    }
    fn schema_package(epoch: u64, schema: u32) -> (Vec<u8>, [u8; 64], Vec<Vec<u8>>) {
        let (k, mut m, p) = crate::tests::fixture();
        m.epoch = epoch;
        m.schema_min = schema;
        m.schema_max = schema;
        let b = serde_json::to_vec(&m).unwrap();
        let sig = k.sign(&crate::signing_bytes(&b).unwrap()).to_bytes();
        (b, sig, p)
    }
    #[test]
    fn schema_transition_cannot_stage_over_an_unreadable_fallback_or_advance_floor() {
        let d = directory();
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        let (b, g, p) = package(1);
        let baseline = s.install_factory(&b, &g, &p).unwrap();
        let before = fs::read(d.path().join("state.json")).unwrap();
        drop(s);
        let (b, g, p) = schema_package(2, 6);
        let hash = manifest_hash(&b);
        let mut s = Store::open(d.path(), key(), 6).unwrap();
        assert_eq!(s.stage(&b, &g, &p), Err(Error::Schema));
        assert_eq!(fs::read(d.path().join("state.json")).unwrap(), before);
        assert!(!d.path().join("versions").join(hash).exists());
        drop(s);
        let mut old = Store::open(d.path(), key(), 5).unwrap();
        assert_eq!(old.stage(&b, &g, &p), Err(Error::Schema));
        assert_eq!(old.choose().unwrap(), baseline);
        assert_eq!(old.floor(), 1);
    }
    #[test]
    fn corrupt_confirmed_group_blocks_admission_before_candidate_files_or_floor() {
        let d = directory();
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        let (b, g, p) = package(1);
        let baseline = s.install_factory(&b, &g, &p).unwrap();
        fs::set_permissions(baseline.join(FILES[0]), fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(baseline.join(FILES[0]), b"corrupt").unwrap();
        let before = fs::read(d.path().join("state.json")).unwrap();
        let (b, g, p) = package(2);
        assert!(s.stage(&b, &g, &p).is_err());
        assert_eq!(fs::read(d.path().join("state.json")).unwrap(), before);
        assert!(!d.path().join("versions").join(manifest_hash(&b)).exists());
    }
    #[test]
    fn compatible_schema_six_group_reopens_and_falls_back_without_lowering_floor() {
        let d = directory();
        let mut s = Store::open(d.path(), key(), 6).unwrap();
        let (b, g, p) = schema_package(1, 6);
        let baseline = s.install_factory(&b, &g, &p).unwrap();
        let (b, g, p) = schema_package(2, 6);
        let candidate = s.stage(&b, &g, &p).unwrap();
        assert!(s.choose().unwrap().ends_with(&candidate));
        drop(s);
        let mut s = Store::open(d.path(), key(), 6).unwrap();
        assert_eq!(s.choose().unwrap(), baseline);
        assert_eq!(s.floor(), 2);
        assert_eq!(s.stage(&b, &g, &p), Err(Error::Rollback));
    }
    #[test]
    fn exact_web_rejection_keeps_floor_and_never_starts_a_failed_trial() {
        let root = directory();
        let mut store = Store::open(root.path(), key(), 5).unwrap();
        let (manifest, signature, payloads) = package(1);
        let baseline = store
            .install_factory(&manifest, &signature, &payloads)
            .unwrap();
        let baseline_hash = store.confirmed_hash().unwrap().to_owned();
        for (epoch, attempt) in [(2, false), (3, true)] {
            let (manifest, signature, payloads) = package(epoch);
            let candidate = store.stage(&manifest, &signature, &payloads).unwrap();
            if attempt {
                assert!(store.choose().unwrap().ends_with(&candidate));
            }
            let before = fs::read(root.path().join("state.json")).unwrap();
            assert_eq!(
                store.reject_web_trial(&"b".repeat(64), &baseline_hash, epoch, || Ok(())),
                Err(Error::Denied)
            );
            assert_eq!(
                store.reject_web_trial(&candidate, &baseline_hash, epoch, || Err(Error::Busy)),
                Err(Error::Busy)
            );
            assert_eq!(fs::read(root.path().join("state.json")).unwrap(), before);
            assert_eq!(
                store.reject_web_trial(&candidate, &baseline_hash, epoch, || Ok(())),
                Ok(true)
            );
            assert_eq!(store.choose().unwrap(), baseline);
            assert_eq!(store.floor(), epoch);
            assert_eq!(
                store.stage(&manifest, &signature, &payloads),
                Err(Error::Rollback)
            );

            drop(store);
            store = Store::open_stable(root.path(), key(), 5).unwrap();
            assert_eq!(
                store.reject_web_trial(&candidate, &baseline_hash, epoch, || Ok(())),
                Ok(false)
            );
        }
        let (manifest, signature, payloads) = package(4);
        let candidate = store.stage(&manifest, &signature, &payloads).unwrap();
        store.choose().unwrap();
        store.confirm(&candidate).unwrap();
        assert_eq!(
            store.reject_web_trial(&candidate, &baseline_hash, 4, || Ok(())),
            Err(Error::Denied)
        );
        let pending = root.path().join("state.next");
        fs::write(&pending, b"unknown interrupted state").unwrap();
        drop(store);
        assert!(matches!(
            Store::open_stable(root.path(), key(), 5),
            Err(Error::Busy)
        ));
        assert_eq!(fs::read(pending).unwrap(), b"unknown interrupted state");
    }

    #[test]
    fn confirmed_factory_failed_candidate_and_epoch_floor_survive_reopen() {
        let d = directory();
        let (mut s, (b, g, p)) = (Store::open(d.path(), key(), 5).unwrap(), package(1));
        let first = s.stage(&b, &g, &p).unwrap();
        let path = s.choose().unwrap();
        assert!(path.ends_with(&first));
        s.confirm(&first).unwrap();
        let (b, g, p) = package(2);
        let second = s.stage(&b, &g, &p).unwrap();
        assert!(s.choose().unwrap().ends_with(&second));
        drop(s);
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        assert!(s.choose().unwrap().ends_with(&first));
        assert_eq!(s.floor(), 2);
        assert_eq!(s.stage(&b, &g, &p), Err(Error::Rollback));
        drop(s);
        let other = SigningKey::from_bytes(&[78; 32]).verifying_key().to_bytes();
        assert!(matches!(
            Store::open(d.path(), other, 5),
            Err(Error::Denied)
        ));
    }
    #[test]
    fn atomic_state_interruption_and_slot_corruption_never_select_bad_payload() {
        let d = directory();
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        let (b, g, p) = package(1);
        let first = s.stage(&b, &g, &p).unwrap();
        s.choose().unwrap();
        s.confirm(&first).unwrap();
        let (b, g, p) = package(2);
        let second = s.stage(&b, &g, &p).unwrap();
        let target = d.path().join("versions").join(&second).join("simhubctl");
        fs::write(target, b"corrupt").unwrap();
        drop(s);
        fs::write(d.path().join("state.next"), b"{torn").unwrap();
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        assert!(s.choose().unwrap().ends_with(&first));
        assert!(!d.path().join("state.next").exists());
        assert_eq!(s.floor(), 2);
    }
    #[test]
    fn locks_symlinks_and_wrong_confirmation_are_rejected() {
        let d = directory();
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        assert!(matches!(Store::open(d.path(), key(), 5), Err(Error::Busy)));
        let (b, g, p) = package(1);
        let hash = s.stage(&b, &g, &p).unwrap();
        assert_eq!(s.confirm(&hash), Err(Error::Denied));
        s.choose().unwrap();
        assert_eq!(s.confirm(&"f".repeat(64)), Err(Error::Denied));
        let p = d.path().join("bad");
        std::os::unix::fs::symlink(d.path().join("state.json"), &p).unwrap();
        assert!(read_checked(&p, 8192).is_err());
    }
    #[test]
    fn dropped_store_releases_duplicated_lock_without_unlocking_its_successor() {
        let d = directory();
        let mut first = Store::open(d.path(), key(), 5).unwrap();
        let (b, g, p) = package(1);
        let factory = first.install_factory(&b, &g, &p).unwrap();
        let before = fs::read(d.path().join("state.json")).unwrap();
        let inherited = first._lock.0.try_clone().unwrap();
        assert!(matches!(Store::open(d.path(), key(), 5), Err(Error::Busy)));
        drop(first);
        let mut successor = Store::open(d.path(), key(), 5)
            .expect("closed store must release its lock even with an inherited FD");
        assert_eq!(successor.floor(), 1);
        assert_eq!(successor.choose().unwrap(), factory);
        assert_eq!(fs::read(d.path().join("state.json")).unwrap(), before);
        drop(inherited);
        assert!(matches!(Store::open(d.path(), key(), 5), Err(Error::Busy)));
        drop(successor);
        assert!(Store::open(d.path(), key(), 5).is_ok());
    }
    #[test]
    fn factory_install_is_idempotent_and_preserves_pending_update_and_floor() {
        let d = directory();
        let (b, g, p) = package(1);
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        let factory = s.install_factory(&b, &g, &p).unwrap();
        assert_eq!(s.choose().unwrap(), factory);
        let (update, sig, payload) = package(2);
        let candidate = s.stage(&update, &sig, &payload).unwrap();
        let before = fs::read(d.path().join("state.json")).unwrap();
        assert_eq!(s.install_factory(&b, &g, &p).unwrap(), factory);
        assert_eq!(fs::read(d.path().join("state.json")).unwrap(), before);
        assert!(s.choose().unwrap().ends_with(&candidate));
        s.confirm(&candidate).unwrap();
        drop(s);
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        // A later boot with the old immutable factory does not downgrade the app.
        assert!(s.install_factory(&b, &g, &p).unwrap().ends_with(&candidate));
        assert_eq!(s.floor(), 2);
        assert_eq!(s.stage(&b, &g, &p), Err(Error::Rollback));
    }
    #[test]
    fn factory_resume_requires_exact_verified_package_and_accepts_attempted_state() {
        for attempted in [false, true] {
            let d = directory();
            let (b, g, p) = package(1);
            let mut s = Store::open(d.path(), key(), 5).unwrap();
            let hash = s.stage(&b, &g, &p).unwrap();
            if attempted {
                s.choose().unwrap();
            }
            drop(s);
            let mut s = Store::open(d.path(), key(), 5).unwrap();
            let (other, sig, payload) = package(2);
            let before = fs::read(d.path().join("state.json")).unwrap();
            assert_eq!(
                s.install_factory(&other, &sig, &payload),
                Err(Error::Denied)
            );
            assert_eq!(fs::read(d.path().join("state.json")).unwrap(), before);
            assert!(s.install_factory(&b, &g, &p).unwrap().ends_with(&hash));
            assert_eq!(s.status()["candidate"], serde_json::Value::Null);
            assert_eq!(s.status()["confirmed"], hash);
        }
    }
    #[test]
    fn missing_ledger_with_existing_slots_is_denied_but_complete_next_recovers() {
        let d = directory();
        let (b, g, p) = package(1);
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        s.install_factory(&b, &g, &p).unwrap();
        drop(s);
        let state = fs::read(d.path().join("state.json")).unwrap();
        fs::remove_file(d.path().join("state.json")).unwrap();
        assert!(matches!(
            Store::open(d.path(), key(), 5),
            Err(Error::Denied)
        ));
        write_new(&d.path().join("state.next"), b"{torn", false).unwrap();
        assert!(matches!(
            Store::open(d.path(), key(), 5),
            Err(Error::Denied)
        ));
        write_new(&d.path().join("state.next"), &state, false).unwrap();
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        assert_eq!(s.floor(), 1);
        assert!(s.choose().is_ok());
    }
    #[test]
    fn factory_signature_payload_and_orphan_slot_fail_closed() {
        let d = directory();
        let (b, g, mut p) = package(1);
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        assert_eq!(s.install_factory(&b, &[0; 64], &p), Err(Error::Signature));
        p[0][20] ^= 1;
        assert_eq!(s.install_factory(&b, &g, &p), Err(Error::Integrity));
        assert!(fs::read_dir(d.path().join("versions"))
            .unwrap()
            .next()
            .is_none());
        let hash = manifest_hash(&b);
        fs::create_dir(d.path().join("versions").join(hash)).unwrap();
        let (_, _, p) = package(1);
        assert_eq!(s.install_factory(&b, &g, &p), Err(Error::Io));
        assert!(!d.path().join("state.json").exists());
    }
    #[test]
    fn one_boot_selection_publishes_the_group_then_falls_back_without_confirming() {
        let d = directory();
        let runtime = directory();
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        let (b, g, p) = package(1);
        let factory = s.install_factory(&b, &g, &p).unwrap();
        let physical = d.path().join("versions");
        assert_eq!(
            s.select_runtime(runtime.path(), &physical).unwrap(),
            factory
        );
        let (b, g, p) = package(2);
        let second = s.stage(&b, &g, &p).unwrap();
        let manifest = physical.join(&second).join("manifest.json");
        assert_eq!(fs::metadata(&manifest).unwrap().mode() & 0o777, 0o600);
        let sig = physical.join(&second).join("manifest.sig");
        assert_eq!(fs::metadata(&sig).unwrap().mode() & 0o777, 0o600);
        let selected = s.select_runtime(runtime.path(), &physical).unwrap();
        assert!(selected.ends_with(&second));
        assert_eq!(fs::metadata(&manifest).unwrap().mode() & 0o777, 0o444);
        assert_eq!(fs::read(&manifest).unwrap(), b);
        assert_eq!(fs::metadata(&sig).unwrap().mode() & 0o777, 0o444);
        assert_eq!(fs::read(&sig).unwrap(), g);
        assert_eq!(fs::metadata(&sig).unwrap().nlink(), 1);
        assert_eq!(
            fs::read_link(runtime.path().join("selected")).unwrap(),
            selected
        );
        assert_eq!(
            fs::metadata(selected.join(FILES[0])).unwrap().mode() & 0o777,
            0o555
        );
        assert_eq!(s.status()["candidate_attempted"], true);
        // A crash after creating a pending runtime link cannot replay the candidate.
        std::os::unix::fs::symlink(&selected, runtime.path().join("selected.next")).unwrap();
        assert_eq!(
            s.select_runtime(runtime.path(), &physical).unwrap(),
            factory
        );
        assert_eq!(s.floor(), 2);
        assert!(!runtime.path().join("selected.next").exists());
    }
    #[test]
    fn wrong_versions_bind_or_unsafe_runtime_path_does_not_consume_candidate() {
        let d = directory();
        let runtime = directory();
        let wrong = directory();
        let mut s = Store::open(d.path(), key(), 5).unwrap();
        let (b, g, p) = package(1);
        s.install_factory(&b, &g, &p).unwrap();
        let (b, g, p) = package(2);
        s.stage(&b, &g, &p).unwrap();
        let before = fs::read(d.path().join("state.json")).unwrap();
        assert_eq!(
            s.select_runtime(runtime.path(), wrong.path()),
            Err(Error::Denied)
        );
        let physical = d.path().join("versions");
        let target = runtime.path().join("selected");
        std::os::unix::fs::symlink("/unexpected/escape", &target).unwrap();
        assert_eq!(
            s.select_runtime(runtime.path(), &physical),
            Err(Error::Denied)
        );
        fs::remove_file(&target).unwrap();
        fs::write(&target, b"do not overwrite").unwrap();
        assert_eq!(
            s.select_runtime(runtime.path(), &physical),
            Err(Error::Denied)
        );
        assert_eq!(fs::read(&target).unwrap(), b"do not overwrite");
        assert_eq!(fs::read(d.path().join("state.json")).unwrap(), before);
    }
    fn forwarding_package(epoch: u64) -> (Vec<u8>, [u8; 64], Vec<Vec<u8>>) {
        let (key, mut m, p) = crate::tests::forwarding_fixture();
        m.epoch = epoch;
        let raw = serde_json::to_vec(&m).unwrap();
        let sig = key.sign(&crate::signing_bytes(&raw).unwrap()).to_bytes();
        (raw, sig, p)
    }
    #[test]
    fn both_exact_groups_stage_select_fallback_and_confirm_without_partial_worker() {
        let d = directory();
        let runtime = directory();
        let mut store = Store::open(d.path(), key(), 5).unwrap();
        let (b, s, p) = package(1);
        store.install_factory(&b, &s, &p).unwrap();
        let (b, s, p) = forwarding_package(2);
        let hash = store.stage(&b, &s, &p).unwrap();
        let selected = store
            .select_runtime(runtime.path(), &d.path().join("versions"))
            .unwrap();
        assert_eq!(selected.file_name().unwrap().to_str().unwrap(), hash);
        assert_eq!(
            fs::metadata(selected.join("rustsimhub-forwarder"))
                .unwrap()
                .mode()
                & 0o777,
            0o555
        );
        let fallback = store.choose().unwrap();
        assert!(!fallback.join("rustsimhub-forwarder").exists());
        assert_eq!(store.floor(), 2);
        let (b, s, p) = forwarding_package(3);
        let hash = store.stage(&b, &s, &p).unwrap();
        store.choose().unwrap();
        store.confirm(&hash).unwrap();
        drop(store);
        let mut store = Store::open(d.path(), key(), 5).unwrap();
        assert!(store
            .choose()
            .unwrap()
            .join("rustsimhub-forwarder")
            .exists());
    }
    #[test]
    fn tampered_worker_or_unsigned_extra_file_cannot_be_selected() {
        let d = directory();
        let mut store = Store::open(d.path(), key(), 5).unwrap();
        let (b, s, p) = package(1);
        let baseline = store.install_factory(&b, &s, &p).unwrap();
        let (b, s, p) = forwarding_package(2);
        let hash = store.stage(&b, &s, &p).unwrap();
        fs::write(
            d.path()
                .join("versions")
                .join(hash)
                .join("rustsimhub-forwarder"),
            b"corrupt worker",
        )
        .unwrap();
        assert_eq!(store.choose().unwrap(), baseline);
        fs::write(baseline.join("rustsimhub-forwarder"), &p[4]).unwrap();
        assert_eq!(store.choose().err(), Some(Error::Integrity));
    }
}
