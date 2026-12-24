// SPDX-License-Identifier: AGPL-3.0-only
//! Durable, single-slot receipt for an explicitly confirmed browser upload.
//! This inbox publishes bytes for maintenance and never selects an application.
use crate::linux::write_frame;
use rustix::fs::{OFlags, RenameFlags, CWD};
use rustsimhub_auth::Auth;
use rustsimhub_policy::{allows, Scope};
use rustsimhub_storage::update_space;
use rustsimhub_wire::{
    AuthCommand, AuthRequest, Response, UpdateBackup, UpdateBackupDeletion, UpdateBackups,
    UpdateCleanup, UpdateRunPhase, UpdateRunRecord, UpdateUpload, UpdateUploadBinding as Binding,
    UpdateUploadRecord as Record, AUTH_PROTOCOL, UPDATE_BACKUPS_PATH, UPDATE_CLEANUP_PATH,
    UPDATE_DELETE_BACKUP, UPDATE_INBOX_ACCEPTED as RECEIPT,
    UPDATE_INBOX_HEADER_LIMIT as HEADER_LIMIT, UPDATE_RUN_LIMIT, UPDATE_RUN_PATH,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{io::AsyncReadExt, net::UnixStream, sync::Semaphore, time::timeout};

mod space;

type Outcome<T> = Result<T, &'static str>;
const SPARE: &str = ".receiving";
const COMPLETED: &str = "completed.json";
const COMPLETED_NEXT: &str = ".completed.next";
const PENDING_SWEEP: Duration = Duration::from_secs(5);
const IDLE_SWEEP: Duration = Duration::from_secs(60);

pub(crate) struct Inbox {
    directory: PathBuf,
    incoming: Arc<Semaphore>,
    published: tokio::sync::Notify,
}
impl Inbox {
    #[cfg(test)]
    pub(crate) fn new(state_directory: &Path) -> Self {
        Self::at(state_directory.join(rustsimhub_wire::UPDATE_INBOX_NAME))
    }

    pub(crate) fn for_device() -> Option<Self> {
        let enabled = std::env::var_os("RUSTSIMHUB_WEB_UPDATE_HEALTH")?;
        if enabled != "1" {
            return None;
        }
        let inbox = Self::at(PathBuf::from("/var/lib/rustsimhub-core/update-upload"));
        // Never fall back to the small business-data partition. The optional
        // Root unit pre-creates and bind-mounts the dedicated application spool.
        inbox
            .check_directory()
            .ok()
            .filter(|present| *present)
            .map(|_| inbox)
    }

    fn at(directory: PathBuf) -> Self {
        Self {
            directory,
            incoming: Arc::new(Semaphore::new(1)),
            published: tokio::sync::Notify::new(),
        }
    }

    fn check_directory(&self) -> Outcome<bool> {
        match fs::symlink_metadata(&self.directory) {
            Ok(meta) if meta.is_dir() && owned(&meta, 0o700) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            _ => Err("inbox_unavailable"),
        }
    }

    fn current(&self) -> Outcome<Option<Record>> {
        if !self.check_directory()? {
            return Ok(None);
        }
        let Some(mut f) = read_file(&self.directory.join(RECEIPT))? else {
            return Ok(None);
        };
        let mut length = [0; 4];
        f.read_exact(&mut length).map_err(|_| "inbox_unavailable")?;
        let length = u32::from_be_bytes(length) as usize;
        if !(1..=HEADER_LIMIT).contains(&length) {
            return Err("inbox_unavailable");
        }
        let mut header = vec![0; length];
        f.read_exact(&mut header).map_err(|_| "inbox_unavailable")?;
        let record: Record = serde_json::from_slice(&header).map_err(|_| "inbox_unavailable")?;
        let size = f.metadata().map_err(|_| "inbox_unavailable")?.len();
        if record.format != 1
            || !record.upload.valid()
            || size != 4 + length as u64 + u64::from(record.upload.length)
        {
            return Err("inbox_unavailable");
        }
        Ok(Some(record))
    }

    fn completed(&self) -> Outcome<Option<Record>> {
        if !self.check_directory()? {
            return Ok(None);
        }
        let Some(file) = read_file(&self.directory.join(COMPLETED))? else {
            return Ok(None);
        };
        let record: Record = read_json(file, "inbox_unavailable")?;
        if record.format != 1 || !record.upload.valid() {
            return Err("inbox_unavailable");
        }
        Ok(Some(record))
    }

    // Called only with the single upload permit held. This scratch name never
    // belongs to a published request. A crash before rename can strand an
    // entire bundle here, even when there is no receipt to process.
    fn clean_interrupted(&self) -> Outcome<()> {
        let pending = self.directory.join(SPARE);
        if self.check_directory()? && read_file(&pending)?.is_some() {
            fs::remove_file(pending).map_err(|_| "inbox_unavailable")?;
            sync_dir(&self.directory)?;
        }
        Ok(())
    }

    fn clean_finished(
        &self,
        phase: impl FnOnce(&UpdateUpload) -> Outcome<Option<UpdateRunPhase>>,
    ) -> Outcome<Duration> {
        let _permit = self.incoming.try_acquire().map_err(|_| "busy")?;
        self.clean_interrupted()?;
        let Some(record) = self.current()? else {
            return Ok(IDLE_SWEEP);
        };
        if !matches!(
            phase(&record.upload)?,
            Some(UpdateRunPhase::Confirmed | UpdateRunPhase::Restored)
        ) {
            return Ok(PENDING_SWEEP);
        }
        // This permit also covers upload replacement. The Root journal is
        // terminal for this exact upload, so maintenance no longer needs it.
        self.write_metadata(COMPLETED, COMPLETED_NEXT, &record)?;
        // Commit the small Owner-bound receipt before removing the payload.
        fs::remove_file(self.directory.join(RECEIPT)).map_err(|_| "inbox_unavailable")?;
        sync_dir(&self.directory)?;
        Ok(IDLE_SWEEP)
    }

    fn write_metadata(
        &self,
        name: &str,
        scratch_name: &str,
        data: &impl serde::Serialize,
    ) -> Outcome<()> {
        let destination = self.directory.join(name);
        read_file(&destination)?;
        let scratch = self.directory.join(scratch_name);
        if read_file(&scratch)?.is_some() {
            fs::remove_file(&scratch).map_err(|_| "inbox_unavailable")?;
        }
        let bytes = serde_json::to_vec(data).map_err(|_| "inbox_unavailable")?;
        if bytes.len() > UPDATE_RUN_LIMIT {
            return Err("inbox_unavailable");
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&scratch)
            .map_err(|_| "inbox_unavailable")?;
        file.write_all(&bytes)
            .and_then(|()| file.sync_all())
            .map_err(|_| "inbox_unavailable")?;
        fs::rename(&scratch, &destination).map_err(|_| "inbox_unavailable")?;
        sync_dir(&self.directory)
    }

    fn queue_backup_deletion(&self, backup: UpdateBackup) -> Outcome<Value> {
        let _permit = self.incoming.try_acquire().map_err(|_| "busy")?;
        if !self.check_directory()? {
            return Err("inbox_unavailable");
        }
        if let Some(upload) = self.current()? {
            let phase = run_phase(Path::new(UPDATE_RUN_PATH), 0, &upload.upload)?;
            if !matches!(
                phase,
                Some(UpdateRunPhase::Confirmed | UpdateRunPhase::Restored)
            ) {
                return Err("update_pending");
            }
        }
        let status = backup_status()?.ok_or("inbox_unavailable")?;
        let cleanup = cleanup_status(&status);
        let removable = |backup: &UpdateBackup| {
            status.backups.contains(backup)
                || cleanup
                    .iter()
                    .flat_map(|cleanup| &cleanup.unlisted)
                    .any(|slot| slot.version == *backup)
        };
        if !removable(&backup) {
            return Err("backup_unavailable");
        }
        let request = self.directory.join(UPDATE_DELETE_BACKUP);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "inbox_unavailable")?
            .as_secs();
        if let Some(file) = read_file(&request)? {
            let prior: UpdateBackupDeletion = read_json(file, "inbox_unavailable")?;
            if prior.current == status.current
                && prior.expires_unix_secs >= now
                && removable(&prior.backup)
            {
                return if prior.backup == backup {
                    Ok(json!({"deletion_queued":true,"epoch":backup.epoch}))
                } else {
                    Err("busy")
                };
            }
        }
        let value = UpdateBackupDeletion {
            current: status.current,
            backup,
            expires_unix_secs: now + 90,
        };
        self.write_metadata(UPDATE_DELETE_BACKUP, ".delete-backup.next", &value)?;
        Ok(json!({"deletion_queued":true,"epoch":value.backup.epoch}))
    }

    fn publish(
        &self,
        record: &Record,
        bytes: &[u8],
        previous_phase: impl FnOnce(&UpdateUpload) -> Outcome<Option<UpdateRunPhase>>,
        reauthorize: impl FnOnce() -> Outcome<()>,
    ) -> Outcome<Value> {
        let pending = self.current()?;
        let replace = pending.is_some();
        let previous = match pending {
            Some(saved) => Some(saved),
            None => self.completed()?,
        };
        if let Some(saved) = previous {
            if saved.binding == record.binding && saved.upload == record.upload {
                reauthorize()?;
                return Ok(receipt(&saved));
            }
            if (replace && saved.binding != record.binding)
                || saved.upload.request_id == record.upload.request_id
                || saved.upload.epoch >= record.upload.epoch
                || !matches!(
                    previous_phase(&saved.upload)?,
                    Some(UpdateRunPhase::Confirmed | UpdateRunPhase::Restored)
                )
            {
                return Err("update_pending");
            }
        }
        if !self.check_directory()? {
            DirBuilder::new()
                .mode(0o700)
                .create(&self.directory)
                .map_err(|_| "inbox_unavailable")?;
            sync_dir(self.directory.parent().ok_or("inbox_unavailable")?)?;
        }
        self.clean_interrupted()?;
        let available = fs2::available_space(&self.directory).map_err(|_| "inbox_unavailable")?;
        if available
            < update_space::required_bytes(bytes.len() as u64, 0)
                .ok_or("insufficient_upload_space")?
        {
            return Err("insufficient_upload_space");
        }
        let pending = self.directory.join(SPARE);
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&pending)
            .map_err(|_| "inbox_unavailable")?;
        let result = (|| {
            let header = serde_json::to_vec(record).map_err(|_| "invalid_update")?;
            if header.len() > HEADER_LIMIT {
                return Err("invalid_update");
            }
            f.write_all(&(header.len() as u32).to_be_bytes())
                .and_then(|()| f.write_all(&header))
                .and_then(|()| f.write_all(bytes))
                .and_then(|()| f.sync_all())
                .map_err(|_| "inbox_unavailable")?;
            reauthorize()?;
            let accepted = self.directory.join(RECEIPT);
            if replace {
                // Keep the old receipt until a fully written, reauthorized
                // successor can replace it in a single directory operation.
                fs::rename(&pending, accepted).map_err(|_| "inbox_unavailable")?;
            } else {
                rustix::fs::renameat_with(CWD, &pending, CWD, accepted, RenameFlags::NOREPLACE)
                    .map_err(|_| "inbox_unavailable")?;
            }
            // Wake the reaper even if syncing the newly visible slot fails.
            self.published.notify_one();
            sync_dir(&self.directory)?;
            Ok(receipt(record))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&pending);
        }
        result
    }
}

pub(crate) async fn clean_finished_uploads(inbox: Option<Arc<Inbox>>) {
    let Some(inbox) = inbox else {
        std::future::pending::<()>().await;
        return;
    };
    loop {
        let worker = Arc::clone(&inbox);
        let delay = tokio::task::spawn_blocking(move || {
            worker.clean_finished(|upload| run_phase(Path::new(UPDATE_RUN_PATH), 0, upload))
        })
        .await
        .ok()
        .and_then(Outcome::ok)
        .unwrap_or(PENDING_SWEEP);
        // notify_one retains a permit if publication races with this wait.
        // Recheck periodically for interrupted work even without a publisher.
        tokio::select! {
            _ = inbox.published.notified() => {},
            _ = tokio::time::sleep(delay) => {},
        }
    }
}

fn owned(meta: &fs::Metadata, mode: u32) -> bool {
    meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o7777 == mode
}

fn read_file(path: &Path) -> Outcome<Option<File>> {
    match OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)
    {
        Ok(file) => {
            let meta = file.metadata().map_err(|_| "inbox_unavailable")?;
            if !meta.is_file() || !owned(&meta, 0o600) || meta.nlink() != 1 {
                return Err("inbox_unavailable");
            }
            Ok(Some(file))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("inbox_unavailable"),
    }
}

fn sync_dir(path: &Path) -> Outcome<()> {
    File::open(path)
        .and_then(|dir| dir.sync_all())
        .map_err(|_| "inbox_unavailable")
}

fn receipt(record: &Record) -> Value {
    json!({"state":"received","request_id":record.upload.request_id,
        "epoch":record.upload.epoch,"manifest_sha256":record.upload.manifest_sha256})
}

fn read_root_json<T: serde::de::DeserializeOwned>(path: &Path, uid: u32) -> Outcome<Option<T>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("inbox_unavailable"),
    };
    let metadata = file.metadata().map_err(|_| "inbox_unavailable")?;
    if !metadata.is_file()
        || metadata.uid() != uid
        || metadata.mode() & 0o7777 != 0o644
        || metadata.nlink() != 1
        || metadata.len() > UPDATE_RUN_LIMIT as u64
    {
        return Err("inbox_unavailable");
    }
    read_json(file, "inbox_unavailable").map(Some)
}

fn read_json<T: serde::de::DeserializeOwned>(file: File, error: &'static str) -> Outcome<T> {
    let mut bytes = Vec::new();
    file.take(UPDATE_RUN_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| error)?;
    if bytes.len() > UPDATE_RUN_LIMIT {
        return Err(error);
    }
    serde_json::from_slice(&bytes).map_err(|_| error)
}

fn backup_status() -> Outcome<Option<UpdateBackups>> {
    let status: Option<UpdateBackups> = read_root_json(Path::new(UPDATE_BACKUPS_PATH), 0)?;
    if status.as_ref().is_some_and(|status| !status.valid()) {
        return Err("inbox_unavailable");
    }
    Ok(status)
}

/// Optional: an older updater does not report it, and a snapshot taken for
/// another running version is never shown or acted on.
fn cleanup_status(backups: &UpdateBackups) -> Option<UpdateCleanup> {
    cleanup_at(Path::new(UPDATE_CLEANUP_PATH), 0, backups)
}

fn cleanup_at(path: &Path, uid: u32, backups: &UpdateBackups) -> Option<UpdateCleanup> {
    read_root_json::<UpdateCleanup>(path, uid)
        .ok()
        .flatten()
        .filter(|cleanup| cleanup.valid() && cleanup.current == backups.current)
}

fn run_phase(path: &Path, uid: u32, upload: &UpdateUpload) -> Outcome<Option<UpdateRunPhase>> {
    let Some(record): Option<UpdateRunRecord> = read_root_json(path, uid)? else {
        return Ok(None);
    };
    if !record.valid() {
        return Err("inbox_unavailable");
    }
    Ok(record.matches(upload).then_some(record.phase))
}

fn visible_receipt(record: &Record, archived: bool) -> Outcome<Option<Value>> {
    let mut value = receipt(record);
    let phase = run_phase(Path::new(UPDATE_RUN_PATH), 0, &record.upload)?;
    if archived
        && !matches!(
            phase,
            Some(UpdateRunPhase::Confirmed | UpdateRunPhase::Restored)
        )
    {
        return Ok(None);
    }
    if let Some(phase) = phase {
        value["phase"] = json!(phase);
    }
    Ok(Some(value))
}

pub(crate) fn owner(auth: &Mutex<Auth>, token: &str, fresh: bool) -> Outcome<Binding> {
    let mut auth = auth.try_lock().map_err(|_| "busy")?;
    let principal = if fresh {
        auth.recent_owner(token)
    } else {
        auth.owner_session(token)
    }
    .map_err(|error| match error {
        rustsimhub_auth::Error::Expired if fresh => "reauth_required",
        _ => "denied",
    })?;
    if !allows(principal.scopes, Scope::UpdateManage) {
        return Err("denied");
    }
    Ok(Binding {
        realm: auth.durable_realm().map_err(|_| "inbox_unavailable")?,
        owner_key: principal.public_key,
        generation: principal.generation,
    })
}

fn uploader(auth: &Mutex<Auth>, token: &str) -> Outcome<(Binding, bool)> {
    let mut auth = auth.try_lock().map_err(|_| "busy")?;
    let p = auth.upload_session(token).map_err(|_| "denied")?;
    Ok((
        Binding {
            realm: auth.durable_realm().map_err(|_| "inbox_unavailable")?,
            owner_key: p.public_key,
            generation: p.generation,
        },
        p.kind == rustsimhub_policy::Kind::Owner,
    ))
}
async fn submit(
    stream: &mut UnixStream,
    auth: Arc<Mutex<Auth>>,
    inbox: Arc<Inbox>,
    token: String,
    upload: UpdateUpload,
) -> Outcome<Value> {
    let expires = Instant::now() + Duration::from_secs(12);
    let (binding, _) = uploader(&auth, &token)?;
    let permit = Arc::clone(&inbox.incoming)
        .try_acquire_owned()
        .map_err(|_| "busy")?;
    let mut bytes = vec![0; upload.length as usize];
    timeout(Duration::from_secs(8), stream.read_exact(&mut bytes))
        .await
        .map_err(|_| "incomplete_upload")?
        .map_err(|_| "incomplete_upload")?;
    let mut extra = [0; 1];
    if timeout(Duration::from_secs(1), stream.read(&mut extra))
        .await
        .map_err(|_| "incomplete_upload")?
        .map_err(|_| "incomplete_upload")?
        != 0
    {
        return Err("invalid_update");
    }
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if format!("{:x}", Sha256::digest(&bytes)) != upload.bundle_sha256 {
            return Err("invalid_update");
        }
        let record = Record {
            format: 1,
            binding,
            upload,
        };
        inbox.publish(
            &record,
            &bytes,
            |previous| run_phase(Path::new(UPDATE_RUN_PATH), 0, previous),
            || {
                if Instant::now() >= expires || uploader(&auth, &token)?.0 != record.binding {
                    return Err("denied");
                }
                Ok(())
            },
        )
    })
    .await
    .map_err(|_| "inbox_unavailable")?
}

pub(crate) async fn handle(
    stream: &mut UnixStream,
    auth: Arc<Mutex<Auth>>,
    inbox: Option<Arc<Inbox>>,
    request: AuthRequest,
) -> Result<(), Box<dyn std::error::Error>> {
    let result = match (inbox, request.command) {
        (Some(inbox), AuthCommand::SubmitUpdateUpload { token, upload }) => {
            submit(stream, auth, inbox, token, upload).await
        }
        (Some(inbox), AuthCommand::UpdateUploadStatus { token }) => {
            tokio::task::spawn_blocking(move || {
                let (binding,is_owner) = uploader(&auth,&token)?;
                let record = inbox.current()?;
                if record
                    .as_ref()
                    .is_some_and(|record| record.binding != binding)
                {
                    return Err("update_pending");
                }
                let receipt = match record {
                    Some(record) => visible_receipt(&record, false)?,
                    None => match inbox.completed()? {
                        Some(record) if record.binding == binding => {
                            visible_receipt(&record, true)?
                        }
                        _ => None,
                    },
                };
                let available = fs2::available_space(&inbox.directory).ok();
                let trial_space = available.and_then(|free| space::sample(&inbox.directory, free));
                let upload_space = available.map(|available| {
                    json!({"available_bytes":available,"reserve_bytes":update_space::RESERVE_BYTES})
                });
                let retention = backup_status()?;
                let cleanup = retention.as_ref().and_then(cleanup_status);
                Ok(
                    json!({"available":true,"can_submit":true,"nas_update":true,"can_delete_backup":is_owner,
                    "receipt":receipt,"retention":retention,"cleanup":cleanup,"upload_space":upload_space,"trial_space":trial_space}),
                )
            })
            .await
            .map_err(|_| "inbox_unavailable")
            .and_then(|value| value)
        }
        (Some(inbox), AuthCommand::DeleteUpdateBackup { token, backup }) => {
            tokio::task::spawn_blocking(move || {
                owner(&auth, &token, false)?;
                inbox.queue_backup_deletion(backup)
            })
            .await
            .map_err(|_| "inbox_unavailable")
            .and_then(|value| value)
        }
        (Some(inbox), AuthCommand::DiscardUpdateUpload { token, request_id }) => {
            tokio::task::spawn_blocking(move || {
                let binding = owner(&auth, &token, true)?;
                let _permit = inbox.incoming.try_acquire().map_err(|_| "busy")?;
                let record = inbox.current()?.ok_or("receipt_missing")?;
                if record.binding != binding
                    || record.upload.request_id != request_id
                    || run_phase(Path::new(UPDATE_RUN_PATH), 0, &record.upload)?
                        == Some(UpdateRunPhase::Running)
                {
                    return Err("update_pending");
                }
                fs::remove_file(inbox.directory.join(RECEIPT)).map_err(|_| "inbox_unavailable")?;
                sync_dir(&inbox.directory)?;
                Ok(json!({"discarded":true,"request_id":request_id}))
            })
            .await
            .map_err(|_| "inbox_unavailable")
            .and_then(|value| value)
        }
        _ => Err("unsupported"),
    }
    .unwrap_or_else(|error| json!({"error":error}));
    let bytes = serde_json::to_vec(&Response {
        protocol: AUTH_PROTOCOL,
        id: request.id,
        result,
    })?;
    timeout(Duration::from_secs(5), write_frame(stream, &bytes)).await??;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn interrupted_upload_cleanup_needs_exclusive_access_and_a_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let inbox = Inbox::new(dir.path());
        fs::create_dir(&inbox.directory).unwrap();
        fs::set_permissions(&inbox.directory, fs::Permissions::from_mode(0o700)).unwrap();
        let pending = inbox.directory.join(SPARE);
        let other = inbox.directory.join("unrelated");
        let sweep = || inbox.clean_finished(|_| panic!("no upload accepted"));
        fs::write(&pending, b"partial").unwrap();
        fs::set_permissions(&pending, fs::Permissions::from_mode(0o600)).unwrap();
        let permit = inbox.incoming.try_acquire().unwrap();
        assert_eq!(sweep(), Err("busy"));
        assert!(pending.exists());
        drop(permit);
        fs::hard_link(&pending, &other).unwrap();
        assert_eq!(sweep(), Err("inbox_unavailable"));
        fs::remove_file(&pending).unwrap();
        symlink(&other, &pending).unwrap();
        assert_eq!(sweep(), Err("inbox_unavailable"));
        assert!(pending.is_symlink());
        fs::remove_file(&pending).unwrap();
        fs::write(&pending, b"partial").unwrap();
        fs::set_permissions(&pending, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(sweep(), Ok(IDLE_SWEEP));
        assert!(!pending.exists());
        assert_eq!(fs::read(other).unwrap(), b"partial");
        sweep().unwrap();
    }

    #[test]
    fn update_upload_status_only_reads_the_matching_root_receipt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("current.json");
        let uid = rustix::process::geteuid().as_raw();
        let mut upload = UpdateUpload {
            request_id: "12345678-1234-4234-8234-123456789abc".into(),
            manifest_sha256: "a".repeat(64),
            bundle_sha256: "c".repeat(64),
            epoch: 115,
            length: 1,
        };
        let run = UpdateRunRecord {
            format: 1,
            request_id: upload.request_id.clone(),
            manifest_sha256: upload.manifest_sha256.clone(),
            epoch: upload.epoch,
            baseline_sha256: "b".repeat(64),
            active_timers: [true, false],
            phase: UpdateRunPhase::Running,
        };
        assert_eq!(run_phase(&path, uid, &upload), Ok(None));
        fs::write(&path, serde_json::to_vec(&run).unwrap()).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            run_phase(&path, uid, &upload),
            Ok(Some(UpdateRunPhase::Running))
        );
        upload.epoch += 1;
        assert_eq!(run_phase(&path, uid, &upload), Ok(None));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(run_phase(&path, uid, &upload).is_err());
        let link = dir.path().join("symlink");
        symlink(&path, &link).unwrap();
        assert!(run_phase(&link, uid, &upload).is_err());
    }

    #[test]
    fn cleanup_report_is_optional_and_bound_to_the_running_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cleanup.json");
        let uid = rustix::process::geteuid().as_raw();
        let version = |epoch, digit: &str| UpdateBackup {
            epoch,
            manifest_sha256: digit.repeat(64),
        };
        let mut backups = UpdateBackups {
            format: 1,
            current: version(206, "a"),
            backups: vec![version(205, "b")],
        };
        assert_eq!(cleanup_at(&path, uid, &backups), None);
        let slot = |version| rustsimhub_wire::UpdateSlot { version, bytes: 10 };
        let mut cleanup = UpdateCleanup {
            format: 1,
            current: version(206, "a"),
            rotates_out: None,
            reclaimable: vec![slot(version(203, "c"))],
            unlisted: vec![slot(version(202, "d"))],
            omitted: 0,
        };
        let write = |cleanup: &UpdateCleanup| {
            fs::write(&path, serde_json::to_vec(cleanup).unwrap()).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        };
        write(&cleanup);
        assert_eq!(cleanup_at(&path, uid, &backups).as_ref(), Some(&cleanup));
        backups.current = version(207, "e");
        assert_eq!(cleanup_at(&path, uid, &backups), None);
        backups.current = version(206, "a");
        cleanup.unlisted.push(slot(version(206, "a")));
        write(&cleanup);
        assert_eq!(cleanup_at(&path, uid, &backups), None);
        // The largest report still fits the shared snapshot limit.
        let many = |prefix: &str| {
            (0..rustsimhub_wire::UPDATE_CLEANUP_LIMIT)
                .map(|i| UpdateBackup {
                    epoch: 9_999_999,
                    manifest_sha256: format!("{prefix}{i:063}"),
                })
                .map(slot)
                .map(|slot| rustsimhub_wire::UpdateSlot {
                    bytes: 99_999_999,
                    ..slot
                })
                .collect()
        };
        cleanup.rotates_out = Some(slot(version(9_999_999, "f")));
        cleanup.reclaimable = many("1");
        cleanup.unlisted = many("2");
        write(&cleanup);
        assert!(cleanup_at(&path, uid, &backups).is_some());
    }

    #[test]
    fn update_upload_replaces_only_a_finished_request_after_reauthorization() {
        let dir = tempfile::tempdir().unwrap();
        let inbox = Inbox::new(dir.path());
        let journal = dir.path().join("current.json");
        let uid = rustix::process::geteuid().as_raw();
        let phase = |upload: &UpdateUpload| run_phase(&journal, uid, upload);
        let binding = Binding {
            realm: "realm".into(),
            owner_key: [7; 32],
            generation: 1,
        };
        let first = Record {
            format: 1,
            binding: binding.clone(),
            upload: UpdateUpload {
                request_id: "12345678-1234-4234-8234-123456789abc".into(),
                manifest_sha256: "a".repeat(64),
                bundle_sha256: "b".repeat(64),
                epoch: 122,
                length: 1,
            },
        };
        let second = Record {
            format: 1,
            binding,
            upload: UpdateUpload {
                request_id: "12345678-1234-4234-8234-123456789abd".into(),
                manifest_sha256: "c".repeat(64),
                epoch: 123,
                ..first.upload.clone()
            },
        };
        let old = inbox.publish(&first, b"a", phase, || Ok(())).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            timeout(Duration::from_secs(1), inbox.published.notified())
                .await
                .unwrap();
        });
        let accepted = inbox.directory.join(RECEIPT);
        let saved = fs::read(&accepted).unwrap();
        let mut run = UpdateRunRecord {
            format: 1,
            request_id: first.upload.request_id.clone(),
            manifest_sha256: first.upload.manifest_sha256.clone(),
            epoch: first.upload.epoch,
            baseline_sha256: "d".repeat(64),
            active_timers: [true, true],
            phase: UpdateRunPhase::Running,
        };
        fs::write(&journal, serde_json::to_vec(&run).unwrap()).unwrap();
        fs::set_permissions(&journal, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            inbox.publish(&second, b"b", phase, || Ok(())),
            Err("update_pending")
        );
        assert_eq!(inbox.publish(&first, b"a", phase, || Ok(())).unwrap(), old);
        assert_eq!(inbox.clean_finished(phase), Ok(PENDING_SWEEP));
        assert_eq!(fs::read(&accepted).unwrap(), saved);
        assert!(inbox.completed().unwrap().is_none());
        run.phase = UpdateRunPhase::Restored;
        fs::write(&journal, serde_json::to_vec(&run).unwrap()).unwrap();
        assert_eq!(
            inbox.publish(&second, b"b", phase, || Err("denied")),
            Err("denied")
        );
        assert_eq!(fs::read(&accepted).unwrap(), saved);
        let permit = inbox.incoming.try_acquire().unwrap();
        assert_eq!(inbox.clean_finished(phase), Err("busy"));
        drop(permit);
        assert_eq!(inbox.clean_finished(phase), Ok(IDLE_SWEEP));
        assert!(!accepted.exists());
        let completed = inbox.completed().unwrap().unwrap();
        assert_eq!(completed.upload, first.upload);
        assert_eq!(completed.binding, first.binding);
        assert_eq!(inbox.publish(&first, b"a", phase, || Ok(())).unwrap(), old);
        assert!(
            !accepted.exists(),
            "an exact retry does not rewrite the finished package"
        );
        let replay = Record {
            format: first.format,
            binding: first.binding.clone(),
            upload: UpdateUpload {
                request_id: "12345678-1234-4234-8234-123456789abe".into(),
                ..first.upload.clone()
            },
        };
        assert_eq!(
            inbox.publish(&replay, b"a", phase, || Ok(())),
            Err("update_pending")
        );
        assert_eq!(
            inbox.publish(&second, b"b", phase, || Ok(())).unwrap()["epoch"],
            123
        );
        inbox.clean_finished(phase).unwrap();
        assert_eq!(inbox.current().unwrap().unwrap().upload, second.upload);
        assert!(!inbox.directory.join(SPARE).exists());
    }
}
