// SPDX-License-Identifier: AGPL-3.0-only
//! One explicit Root maintenance trial. Live-health confirmation is separate.
use super::{systemd::runtime_capture, web_upload, *};
use crate::{runtime_observation::RuntimeObservation, store::inspection::ReadOnlyState};
use fs2::FileExt;
use rustsimhub_wire::{UpdateRunPhase, UpdateRunRecord, UPDATE_RUN_LIMIT};
use std::os::unix::fs::PermissionsExt;
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FORWARDING: &str = "/var/lib/rustsimhub/rustsimhub-v1/system/forwarding/enabled.json";
const RECONCILE: &str = "rustsimhub-forwarder-reconcile.service";
const BOOT: &str = "rustsimhub-forwarder-boot.service";
const WORKER: &str = "rustsimhub-forwarder.service";

fn forwarding_enabled() -> Result<bool> {
    match Observation::capture(Path::new(FORWARDING))?.stamp {
        None => Ok(false),
        Some(m) if m.uid == 0 && m.mode & 0o170022 == 0o100000 && m.links == 1 => Ok(true),
        _ => Err(Error::Denied),
    }
}

fn should_reconcile(enabled: bool, attempted: bool, elapsed: Duration, states: [&str; 3]) -> bool {
    enabled
        && !attempted
        && elapsed >= Duration::from_secs(3)
        && states.iter().all(|s| matches!(*s, "inactive" | "failed"))
}

const APP_GROUP: &str = "rustsimhub-app.target";
const JOURNAL: &str = "/var/lib/rustsimhub/rustsimhub-v1/system/web-update";
const TIMERS: [(&str, &str); 2] = [
    (
        "rustsimhub-usage-checkin.timer",
        "rustsimhub-usage-checkin.service",
    ),
    (
        "rustsimhub-sim-sms-storage.timer",
        "rustsimhub-sim-sms-storage.service",
    ),
];

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrialResult {
    AwaitingHealthConfirmation,
    Confirmed,
    RejectedAndRestored,
}

fn capture(program: &str, arguments: &[&str], budget: Duration) -> Result<Vec<u8>> {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .env_clear()
        .env("LC_ALL", "C")
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    runtime_capture(command, budget)
}

fn systemd(arguments: &[&str]) -> Result<Vec<u8>> {
    capture("/usr/bin/systemctl", arguments, Duration::from_secs(12))
}

fn unit_state(unit: &str) -> Result<String> {
    unit_property(unit, "ActiveState")
}

fn unit_property(unit: &str, property: &str) -> Result<String> {
    let raw = systemd(&["--system", "show", "--value", "-p", property, unit])?;
    let state = std::str::from_utf8(&raw).map_err(|_| Error::Invalid)?;
    let state = state.strip_suffix('\n').ok_or(Error::Invalid)?;
    if state.is_empty() || state.contains('\n') {
        return Err(Error::Invalid);
    }
    Ok(state.to_owned())
}

fn calls_idle(output: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(output)
        .map_err(|_| Error::Invalid)?
        .trim();
    if matches!(text, "No calls were found" | "No calls were found.") {
        return Ok(());
    }
    let mut count = 0;
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let path = fields
            .next()
            .and_then(|field| field.strip_prefix("/org/freedesktop/ModemManager1/Call/"));
        if !path.is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
            || !matches!(fields.next(), Some("incoming" | "outgoing"))
            || fields.next() != Some("(terminated)")
            || fields.next().is_some()
        {
            return Err(Error::Busy);
        }
        count += 1;
    }
    if !(1..=64).contains(&count) {
        return Err(Error::Busy);
    }
    Ok(())
}

fn check_idle() -> Result<()> {
    calls_idle(&capture(
        "/usr/bin/mmcli",
        &["--timeout=3", "-m", "any", "--voice-list-calls"],
        Duration::from_secs(4),
    )?)
}

fn runner_lock() -> Result<File> {
    let dir = Path::new("/run/rustsimhub-app");
    let stat = denied_io(fs::symlink_metadata(dir))?;
    if !stat.is_dir() || stat.uid() != 0 || stat.mode() & 0o7777 != 0o755 {
        return Err(Error::Denied);
    }
    let lock = denied_io(
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(dir.join(".web-trial.lock")),
    )?;
    let stat = denied_io(lock.metadata())?;
    if !stat.is_file()
        || stat.uid() != 0
        || stat.mode() & 0o7777 != 0o600
        || stat.nlink() != 1
        || stat.len() != 0
    {
        return Err(Error::Denied);
    }
    lock.try_lock_exclusive().map_err(|_| Error::Busy)?;
    Ok(lock)
}

trait Trial {
    fn standby(&mut self) -> Result<()>;
    fn stop(&self) -> Result<()>;
    fn admit(&self) -> Result<()>;
    fn start(&self) -> Result<()>;
    fn observe(&self, candidate: bool) -> Result<()>;
    fn confirm(&self) -> Result<bool>;
    fn recover(&self) -> Result<()>;
    fn restore_timers(&self) -> Result<()>;
}

fn execute(trial: &mut impl Trial) -> Result<TrialResult> {
    let mut touched_application = false;
    let mut phase = "standby";
    let attempt = (|| {
        trial.standby()?;
        // A timed-out stop may already have changed the group.
        touched_application = true;
        phase = "stop";
        trial.stop()?;
        phase = "admit";
        trial.admit()?;
        phase = "start";
        trial.start()?;
        phase = "observe";
        trial.observe(true)?;
        phase = "confirm";
        trial.confirm()
    })();
    let result = match attempt {
        Ok(true) => Ok(TrialResult::Confirmed),
        Ok(false) => Ok(TrialResult::AwaitingHealthConfirmation),
        Err(error) if touched_application => {
            eprintln!("web application trial failed at {phase}: {error:?}");
            trial.recover().map(|()| TrialResult::RejectedAndRestored)
        }
        Err(error) => Err(error),
    };
    let timers = trial.restore_timers();
    result.and_then(|result| timers.map(|()| result))
}

struct SystemTrial<'a> {
    request: &'a str,
    manifest: &'a str,
    baseline: String,
    auto_confirm: bool,
    active_timers: [bool; 2],
}

impl Trial for SystemTrial<'_> {
    fn standby(&mut self) -> Result<()> {
        for ((timer, _), active) in TIMERS.into_iter().zip(self.active_timers) {
            if active {
                systemd(&["--system", "stop", timer])?;
            }
        }
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            if TIMERS.iter().all(|(timer, service)| {
                unit_state(timer).is_ok_and(|state| state == "inactive")
                    && unit_state(service)
                        .is_ok_and(|state| matches!(state.as_str(), "inactive" | "failed"))
            }) {
                break;
            }
            if Instant::now() >= until {
                return Err(Error::Busy);
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        check_idle()
    }

    fn stop(&self) -> Result<()> {
        // Wait for the actual writers and selector, not only the target's
        // stop job. Propagated PartOf jobs may still be in flight.
        let mut units = vec![
            APP_GROUP,
            "rustsimhub-app-select.service",
            "rustsimhub-core.service",
            "rustsimhub-edge.service",
            "rustsimhub-media.service",
        ];
        for optional in [
            BOOT,
            RECONCILE,
            WORKER,
            "rustsimhub-setup-ap.service",
            "rustsimhub-setup-edge.service",
        ] {
            match unit_property(optional, "LoadState")?.as_str() {
                "loaded" => units.push(optional),
                "not-found" => {}
                _ => return Err(Error::Denied),
            }
        }
        let mut stop = vec!["--system", "stop"];
        stop.extend(units.iter().copied());
        systemd(&stop)?;
        for unit in units {
            if !matches!(unit_state(unit)?.as_str(), "inactive" | "failed") {
                return Err(Error::Busy);
            }
        }
        super::systemd::web_trial_stopped()
    }

    fn admit(&self) -> Result<()> {
        check_idle()?;
        let result = web_upload::admit_web_upload(self.request, self.manifest)?;
        if result.staged.as_deref() != Some(self.manifest) {
            return Err(Error::Denied);
        }
        Ok(())
    }

    fn start(&self) -> Result<()> {
        systemd(&["--system", "start", APP_GROUP]).map(|_| ())
    }

    fn observe(&self, candidate: bool) -> Result<()> {
        let expected = if candidate {
            self.manifest
        } else {
            &self.baseline
        };
        let started = Instant::now();
        let budget = Duration::from_secs(if self.auto_confirm { 40 } else { 12 });
        let mut reconciled = false;
        let mut ready_since = None;
        while started.elapsed() < budget {
            // The root marker is a startup hint only. Core must still attest
            // the actual policy, worker generation and live lease at commit.
            let enabled = self.auto_confirm && forwarding_enabled()?;
            if enabled && !reconciled && started.elapsed() >= Duration::from_secs(3) {
                let states = [
                    unit_state(WORKER)?,
                    unit_state(BOOT)?,
                    unit_state(RECONCILE)?,
                ];
                if should_reconcile(
                    enabled,
                    reconciled,
                    started.elapsed(),
                    states.each_ref().map(String::as_str),
                ) {
                    // Never reset failed units or clear a manager rate limit.
                    systemd(&["--system", "--no-block", "start", RECONCILE])?;
                    reconciled = true;
                    eprintln!("web trial requested forwarding policy reconciliation");
                }
            }
            let ready = RuntimeObservation::observe().is_ok_and(|runtime| {
                (!self.auto_confirm || runtime.worker_matches(enabled))
                    && runtime.selected_version(expected, candidate) == Ok(true)
            });
            if ready && started.elapsed() < budget {
                if !self.auto_confirm {
                    return Ok(());
                }
                let (previous, since) =
                    ready_since.get_or_insert_with(|| (enabled, Instant::now()));
                if *previous != enabled {
                    ready_since = None;
                } else if since.elapsed() >= Duration::from_secs(2) {
                    return Ok(());
                }
            } else {
                ready_since = None;
            }
            std::thread::sleep(Duration::from_millis(350));
        }
        Err(Error::Busy)
    }

    fn confirm(&self) -> Result<bool> {
        if !self.auto_confirm {
            return Ok(false);
        }
        match crate::runtime_observation::confirmation::confirm_web_running_trial(
            self.request,
            self.manifest,
        ) {
            Ok(_) => Ok(true),
            Err(error) => {
                // An acknowledgement lost after publication is distinguishable
                // by the original ledger. Never re-run confirmation or revert it.
                let state = ReadOnlyState::observe()?;
                let (selected, _, attempted, pending) = state.runtime_version()?;
                if !attempted && !pending && selected == self.manifest {
                    Ok(true)
                } else {
                    Err(error)
                }
            }
        }
    }

    fn recover(&self) -> Result<()> {
        // The existing group OnFailure may already have restored the baseline.
        let state = ReadOnlyState::observe()?;
        let (selected, _, attempted, _) = state.runtime_version()?;
        let pending = state.pending_trial_hash()?.map(str::to_owned);
        if pending.as_deref().is_some_and(|hash| hash != self.manifest)
            || (selected != self.baseline && selected != self.manifest)
        {
            return Err(Error::Denied);
        }
        if pending.is_none() && (attempted || selected != self.baseline) {
            return Err(Error::Denied);
        }
        drop(state);
        if pending.is_some() {
            check_idle()?;
            self.stop()?;
            web_upload::reject_web_trial(self.request, self.manifest)?;
        }
        self.start()?;
        self.observe(false)?;
        if self.auto_confirm {
            discard_failed_confirmation()?;
        }
        Ok(())
    }

    fn restore_timers(&self) -> Result<()> {
        let mut last = Ok(());
        for ((timer, _), active) in TIMERS.into_iter().zip(self.active_timers) {
            if active {
                if let Err(error) = systemd(&["--system", "start", timer]) {
                    last = Err(error);
                }
            }
        }
        last
    }
}

fn discard_failed_confirmation() -> Result<()> {
    let dir = Path::new(super::running::WEB_SCRATCH);
    let meta = denied_io(fs::symlink_metadata(dir))?;
    if !meta.is_dir() || meta.uid() != 0 || meta.mode() & 0o7777 != 0o700 {
        return Err(Error::Denied);
    }
    // Only after the intact original version has been re-observed. This is
    // uncommitted scratch, never the updater ledger's recoverable state.next.
    let path = dir.join("confirmation.next");
    if Observation::capture(&path)?.stamp.is_some() {
        private_file(&path, 0, 0o600, 8192)?;
        denied_io(fs::remove_file(path))?;
        denied_io(File::open(dir).and_then(|dir| dir.sync_all()))?;
    }
    Ok(())
}

// Only before a journal entry or service action. A failed observation is
// discarded, never renewed. No retry on a busy call, pending version,
// upload validation, integrity failure, or after touching the application.
fn sample_preflight<T>(phase: &'static str, mut sample: impl FnMut() -> Result<T>) -> Result<T> {
    let first = sample();
    if matches!(first, Err(Error::Busy)) {
        eprintln!("web preflight {phase}: busy, resampling once");
        std::thread::sleep(Duration::from_millis(250));
        sample()
    } else {
        first
    }
    .inspect_err(|error| eprintln!("web preflight {phase}: {error:?}"))
}

// Writers are still live. Count their WALs as possible checkpoint growth;
// save() repeats the check with the stopped, validated database snapshot.
fn preflight_space(state: &Path, upload: u64, available: u64) -> Result<()> {
    let mut total = 0_u64;
    for name in [
        "store.sqlite3",
        "store.sqlite3-wal",
        "forwarding/outbox.sqlite3",
        "forwarding/outbox.sqlite3-wal",
    ] {
        match fs::symlink_metadata(state.join(name)) {
            Ok(meta) if meta.is_file() => {
                total = total.checked_add(meta.len()).ok_or(Error::Io)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && name != "store.sqlite3" => {}
            _ => return Err(Error::Denied),
        }
    }
    super::web_backup::check_capacity(available, upload, total)
}

fn prepare<'a>(request: &'a str, manifest: &'a str) -> Result<SystemTrial<'a>> {
    if !rustsimhub_wire::UpdateUpload::valid_reference(request, manifest) {
        return Err(Error::Invalid);
    }
    let auto_confirm = Observation::capture(Path::new("/").join(WEB_HEALTH_DROP).as_path())?
        .stamp
        .is_some();
    if auto_confirm {
        sample_preflight("root profile", super::running::Root::observe_web_ap)?;
    }
    check_idle().inspect_err(|error| eprintln!("web preflight calls: {error:?}"))?;
    let upload = web_upload::check_web_upload(request, manifest)
        .inspect_err(|error| eprintln!("web preflight package: {error:?}"))?;
    let state = ReadOnlyState::observe()
        .inspect_err(|error| eprintln!("web preflight ledger: {error:?}"))?;
    let (baseline, _, attempted, pending) = state.runtime_version()?;
    if attempted || pending {
        return Err(Error::Busy);
    }
    let baseline = baseline.to_owned();
    drop(state);
    if !sample_preflight("running baseline", || {
        RuntimeObservation::observe()?.selected_version(&baseline, false)
    })? {
        eprintln!("web preflight running baseline: selection mismatch");
        return Err(Error::Busy);
    }
    // A pending upload bypasses the idle retention pass. Reclaim before
    // writing the running journal or stopping services, with both runner and
    // Store locks held. The selector still points at the confirmed version.
    {
        use crate::store::{read_root_release_key, Store};
        let store = Store::open_stable(Path::new(web_upload::APP), read_root_release_key()?, 6)?;
        store.reclaim_application_space(
            Path::new("/run/rustsimhub-app"),
            Path::new("/opt/rustsimhub/versions"),
        )?;
        let available = denied_io(fs2::available_space(web_upload::WEB_BACKUP_ROOT))?
            .min(denied_io(fs2::available_space("/opt/rustsimhub/versions"))?);
        preflight_space(&Path::new("/").join(STATE), upload, available)
            .inspect_err(|error| eprintln!("web preflight capacity: {error:?}"))?;
    }
    let mut active_timers = [false; 2];
    for ((timer, _), active) in TIMERS.into_iter().zip(&mut active_timers) {
        *active = match unit_state(timer)?.as_str() {
            "active" => true,
            "inactive" => false,
            _ => return Err(Error::Busy),
        };
    }
    Ok(SystemTrial {
        request,
        manifest,
        baseline,
        auto_confirm,
        active_timers,
    })
}

pub fn run_web_trial(request: &str, manifest: &str) -> Result<TrialResult> {
    if rustix::process::geteuid().as_raw() != 0 {
        return Err(Error::Denied);
    }
    let _lock = runner_lock()?;
    execute(&mut prepare(request, manifest)?)
}

fn journal_directory(path: &Path, uid: u32) -> Result<()> {
    let meta = denied_io(fs::symlink_metadata(path))?;
    if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o7777 != 0o755 {
        return Err(Error::Denied);
    }
    Ok(())
}

fn read_run(path: &Path, uid: u32) -> Result<Option<UpdateRunRecord>> {
    journal_directory(path, uid)?;
    let file = path.join("current.json");
    if Observation::capture(&file)?.stamp.is_none() {
        return Ok(None);
    }
    let handle = private_file(&file, uid, 0o644, UPDATE_RUN_LIMIT as u64)?;
    let mut bytes = Vec::new();
    denied_io(
        handle
            .take(UPDATE_RUN_LIMIT as u64 + 1)
            .read_to_end(&mut bytes),
    )?;
    let run: UpdateRunRecord = serde_json::from_slice(&bytes).map_err(|_| Error::Integrity)?;
    if bytes.len() > UPDATE_RUN_LIMIT || !run.valid() {
        return Err(Error::Integrity);
    }
    Ok(Some(run))
}

fn write_run(path: &Path, uid: u32, run: &UpdateRunRecord) -> Result<()> {
    if !run.valid() {
        return Err(Error::Invalid);
    }
    let bytes = serde_json::to_vec(run).map_err(|_| Error::Invalid)?;
    publish_journal(path, uid, "current", &bytes)
}

fn publish_journal(path: &Path, uid: u32, name: &str, bytes: &[u8]) -> Result<()> {
    journal_directory(path, uid)?;
    let next = path.join(format!(".{name}.next"));
    if let Some(stamp) = Observation::capture(&next)?.stamp {
        let mode = stamp.mode & 0o7777;
        if ![0o600, 0o644].contains(&mode) {
            return Err(Error::Denied);
        }
        // An unrenamed journal has never authorized maintenance or replaced the
        // previous record. Only discard this exact private scratch entry.
        private_file(&next, uid, mode, UPDATE_RUN_LIMIT as u64)?;
        denied_io(fs::remove_file(&next))?;
    }
    crate::store::write_new(&next, bytes, false)?;
    let file = private_file(&next, uid, 0o600, UPDATE_RUN_LIMIT as u64)?;
    denied_io(file.set_permissions(fs::Permissions::from_mode(0o644)))?;
    denied_io(file.sync_all())?;
    denied_io(fs::rename(next, path.join(format!("{name}.json"))))?;
    denied_io(File::open(path).and_then(|dir| dir.sync_all()))
}

fn maintain_backups(journal: &Path) -> Result<()> {
    use crate::store::{read_root_release_key, Store};
    use rustsimhub_wire::{UpdateBackupDeletion, UPDATE_DELETE_BACKUP};
    web_upload::checked_spool()?;
    let mut store = Store::open_stable(Path::new(web_upload::APP), read_root_release_key()?, 6)?;
    let runtime = Path::new("/run/rustsimhub-app");
    let versions = Path::new("/opt/rustsimhub/versions");
    let sampled = store.retention_status(runtime, versions)?;
    let request = Path::new(web_upload::WEB_INBOX).join(UPDATE_DELETE_BACKUP);
    if Observation::capture(&request)?.stamp.is_some() {
        let file = private_file(
            &request,
            web_upload::CORE_UID,
            0o600,
            UPDATE_RUN_LIMIT as u64,
        )?;
        let mut bytes = Vec::new();
        denied_io(
            file.take(UPDATE_RUN_LIMIT as u64 + 1)
                .read_to_end(&mut bytes),
        )?;
        let deletion: UpdateBackupDeletion =
            serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Invalid)?
            .as_secs();
        if deletion.current == sampled.current
            && (now..=now.saturating_add(90)).contains(&deletion.expires_unix_secs)
        {
            if sampled.backups.contains(&deletion.backup) {
                store.remove_retained_application(
                    runtime,
                    versions,
                    deletion.backup.epoch,
                    &deletion.backup.manifest_sha256,
                )?;
            } else {
                store.remove_unlisted_application(runtime, versions, &deletion.backup)?;
            }
        }
    }
    store.prune_unreferenced_applications(runtime, versions)?;
    let current = store.retention_status(runtime, versions)?;
    if !current.valid() {
        return Err(Error::Integrity);
    }
    let cleanup = store.cleanup_status(runtime, versions)?;
    if !cleanup.valid() {
        return Err(Error::Integrity);
    }
    publish_snapshot(journal, "cleanup", &cleanup)?;
    publish_snapshot(journal, "backups", &current)
}

/// Idle timers should not keep rewriting an unchanged public snapshot.
fn publish_snapshot(journal: &Path, name: &str, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|_| Error::Invalid)?;
    if bytes.len() > UPDATE_RUN_LIMIT {
        return Err(Error::Invalid);
    }
    let path = journal.join(format!("{name}.json"));
    if crate::store::read_checked(&path, UPDATE_RUN_LIMIT).is_ok_and(|previous| previous == bytes) {
        return Ok(());
    }
    publish_journal(journal, 0, name, &bytes)
}

fn reconciled_phase(
    run: &UpdateRunRecord,
    selected: &str,
    epoch: u64,
    pending: bool,
) -> Option<UpdateRunPhase> {
    if !pending && selected == run.manifest_sha256 && epoch == run.epoch {
        Some(UpdateRunPhase::Confirmed)
    } else {
        None
    }
}

fn recover_run(run: &UpdateRunRecord) -> Result<UpdateRunPhase> {
    let state = ReadOnlyState::observe()?;
    let (selected, epoch, _, pending) = state.runtime_version()?;
    let confirmed = reconciled_phase(run, selected, epoch, pending);
    drop(state);
    let trial = SystemTrial {
        request: &run.request_id,
        manifest: &run.manifest_sha256,
        baseline: run.baseline_sha256.clone(),
        auto_confirm: true,
        active_timers: run.active_timers,
    };
    let result = if let Some(phase) = confirmed {
        Ok(phase)
    } else {
        trial.recover().map(|()| UpdateRunPhase::Restored)
    };
    let timers = trial.restore_timers();
    result.and_then(|phase| timers.map(|()| phase))
}

fn write_completed_run(
    journal: &Path,
    uid: u32,
    run: &UpdateRunRecord,
    refresh_retention: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if matches!(
        run.phase,
        UpdateRunPhase::Confirmed | UpdateRunPhase::Restored
    ) {
        // Status polling ends on a terminal receipt. Publish the current
        // version and prune rejected/unreferenced slots before writing the
        // terminal receipt so retry uploads see freed space right away.
        refresh_retention()?;
    }
    write_run(journal, uid, run)
}

/// The systemd timer consumes the one fixed inbox. Crash recovery always
/// resolves the previous journal before looking for a new request.
pub fn process_web_upload() -> Result<()> {
    let uid = rustix::process::geteuid().as_raw();
    if uid != 0 {
        return Err(Error::Denied);
    }
    let _lock = runner_lock()?;
    let journal = Path::new(JOURNAL);
    let previous = match read_run(journal, uid)? {
        Some(mut run) if run.phase == UpdateRunPhase::Running => {
            run.phase = recover_run(&run)?;
            return write_completed_run(journal, uid, &run, || maintain_backups(journal));
        }
        previous => previous,
    };

    let Some(upload) = web_upload::pending_upload()? else {
        return maintain_backups(journal);
    };
    if let Some(run) = previous {
        if run.request_id == upload.request_id {
            return if run.matches(&upload) {
                maintain_backups(journal)
            } else {
                Err(Error::Denied)
            };
        }
    }
    let mut trial = prepare(&upload.request_id, &upload.manifest_sha256)?;
    if !trial.auto_confirm {
        return Err(Error::Denied);
    }
    let mut run = UpdateRunRecord {
        format: 1,
        request_id: upload.request_id.clone(),
        manifest_sha256: upload.manifest_sha256.clone(),
        epoch: upload.epoch,
        baseline_sha256: trial.baseline.clone(),
        active_timers: trial.active_timers,
        phase: UpdateRunPhase::Running,
    };
    write_run(journal, uid, &run)?;
    run.phase = match execute(&mut trial)? {
        TrialResult::Confirmed => UpdateRunPhase::Confirmed,
        TrialResult::RejectedAndRestored => UpdateRunPhase::Restored,
        TrialResult::AwaitingHealthConfirmation => return Err(Error::Integrity),
    };
    write_completed_run(journal, uid, &run, || maintain_backups(journal))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn preflight_only_resamples_a_busy_read_once() {
        for (first, second, expected, calls) in [
            (Err(Error::Busy), Ok(true), Ok(true), 2),
            (Err(Error::Busy), Err(Error::Busy), Err(Error::Busy), 2),
            (
                Err(Error::Busy),
                Err(Error::Integrity),
                Err(Error::Integrity),
                2,
            ),
            (Err(Error::Integrity), Ok(true), Err(Error::Integrity), 1),
            (Err(Error::Denied), Ok(true), Err(Error::Denied), 1),
            (Err(Error::Io), Ok(true), Err(Error::Io), 1),
            (Ok(false), Ok(true), Ok(false), 1),
        ] {
            let mut n = 0;
            let result = sample_preflight("test", || {
                n += 1;
                if n == 1 {
                    first
                } else {
                    second
                }
            });
            assert_eq!((result, n), (expected, calls));
        }
    }

    #[test]
    fn forwarding_waits_for_boot_and_reconciles_once_only_when_enabled() {
        let idle = ["inactive", "failed", "inactive"];
        let t = Duration::from_secs(3);
        assert!(should_reconcile(true, false, t, idle));
        assert!(!should_reconcile(false, false, t, idle));
        assert!(!should_reconcile(true, true, t, idle));
        assert!(!should_reconcile(true, false, Duration::from_secs(2), idle));
        for i in 0..3 {
            for state in ["active", "activating", "deactivating", "unknown"] {
                let mut states = idle;
                states[i] = state;
                assert!(!should_reconcile(true, false, t, states));
            }
        }
    }

    struct Probe {
        fail: &'static str,
        log: RefCell<Vec<&'static str>>,
    }
    impl Probe {
        fn call(&self, name: &'static str) -> Result<()> {
            self.log.borrow_mut().push(name);
            if name == self.fail {
                Err(Error::Busy)
            } else {
                Ok(())
            }
        }
    }
    impl Trial for Probe {
        fn standby(&mut self) -> Result<()> {
            self.call("standby")
        }
        fn stop(&self) -> Result<()> {
            self.call("stop")
        }
        fn admit(&self) -> Result<()> {
            self.call("admit")
        }
        fn start(&self) -> Result<()> {
            self.call("start")
        }
        fn observe(&self, _: bool) -> Result<()> {
            self.call("observe")
        }
        fn confirm(&self) -> Result<bool> {
            self.call("confirm")?;
            Ok(self.fail == "success")
        }
        fn recover(&self) -> Result<()> {
            self.call("restore baseline")
        }
        fn restore_timers(&self) -> Result<()> {
            self.call("restore timers")
        }
    }

    #[test]
    fn insufficient_space_after_reclaim_keeps_services_running() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        fs::create_dir(state.join("forwarding")).unwrap();
        fs::write(state.join("store.sqlite3"), [0; 8]).unwrap();
        fs::write(state.join("store.sqlite3-wal"), [0; 3]).unwrap();
        fs::write(state.join("forwarding/outbox.sqlite3"), [0; 4]).unwrap();
        let required = 16 * 1024 * 1024 + 100 + 15;
        let mut probe = Probe {
            fail: "",
            log: RefCell::default(),
        };
        let result = preflight_space(state, 100, required - 1).and_then(|_| execute(&mut probe));
        assert_eq!(result, Err(Error::Io));
        assert!(probe.log.borrow().is_empty());
        assert_eq!(preflight_space(state, 100, required), Ok(()));
        assert_eq!(preflight_space(state, u64::MAX, u64::MAX), Err(Error::Io));
    }

    #[test]
    fn web_trial_restores_after_failed_start_and_never_confirms_on_process_state() {
        for (fail, expected, steps) in [
            (
                "",
                Ok(TrialResult::AwaitingHealthConfirmation),
                vec![
                    "standby",
                    "stop",
                    "admit",
                    "start",
                    "observe",
                    "confirm",
                    "restore timers",
                ],
            ),
            (
                "standby",
                Err(Error::Busy),
                vec!["standby", "restore timers"],
            ),
            (
                "start",
                Ok(TrialResult::RejectedAndRestored),
                vec![
                    "standby",
                    "stop",
                    "admit",
                    "start",
                    "restore baseline",
                    "restore timers",
                ],
            ),
        ] {
            let mut probe = Probe {
                fail,
                log: RefCell::new(vec![]),
            };
            assert_eq!(execute(&mut probe), expected);
            assert_eq!(probe.log.into_inner(), steps);
        }
    }

    #[test]
    fn web_trial_confirms_only_after_the_health_handshake() {
        for (fail, expected) in [
            ("success", TrialResult::Confirmed),
            ("confirm", TrialResult::RejectedAndRestored),
        ] {
            let mut probe = Probe {
                fail,
                log: RefCell::new(vec![]),
            };
            assert_eq!(execute(&mut probe), Ok(expected));
            assert_eq!(&probe.log.borrow()[4..6], ["observe", "confirm"]);
        }
    }

    #[test]
    fn web_trial_journal_recovers_only_the_exact_confirmed_request() {
        let directory = tempfile::tempdir().unwrap();
        fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o755)).unwrap();
        let uid = rustix::process::geteuid().as_raw();
        let run = UpdateRunRecord {
            format: 1,
            request_id: "12345678-1234-4234-8234-123456789abc".into(),
            manifest_sha256: "a".repeat(64),
            epoch: 115,
            baseline_sha256: "b".repeat(64),
            active_timers: [true, false],
            phase: UpdateRunPhase::Running,
        };
        write_run(directory.path(), uid, &run).unwrap();
        assert_eq!(read_run(directory.path(), uid).unwrap(), Some(run));
        let mut run = read_run(directory.path(), uid).unwrap().unwrap();
        assert_eq!(
            reconciled_phase(&run, &run.manifest_sha256, 114, false),
            None
        );
        assert_eq!(
            reconciled_phase(&run, &run.manifest_sha256, 115, true),
            None
        );
        assert_eq!(
            reconciled_phase(&run, &run.baseline_sha256, 115, false),
            None
        );
        let next = directory.path().join(".current.next");
        crate::store::write_new(&next, b"interrupted journal publication", false).unwrap();
        assert_eq!(
            read_run(directory.path(), uid).unwrap().unwrap().phase,
            UpdateRunPhase::Running
        );
        run.phase = reconciled_phase(&run, &run.manifest_sha256, 115, false).unwrap();
        write_run(directory.path(), uid, &run).unwrap();
        assert_eq!(read_run(directory.path(), uid).unwrap(), Some(run));
        assert!(!next.exists());
    }

    #[test]
    fn confirmed_receipt_waits_for_the_current_version_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let journal = directory.path();
        fs::set_permissions(journal, fs::Permissions::from_mode(0o755)).unwrap();
        let uid = rustix::process::geteuid().as_raw();
        let mut run = UpdateRunRecord {
            format: 1,
            request_id: "12345678-1234-4234-8234-123456789abc".into(),
            manifest_sha256: "a".repeat(64),
            epoch: 128,
            baseline_sha256: "b".repeat(64),
            active_timers: [true, false],
            phase: UpdateRunPhase::Running,
        };
        write_run(journal, uid, &run).unwrap();
        run.phase = UpdateRunPhase::Confirmed;
        assert_eq!(
            write_completed_run(journal, uid, &run, || Err(Error::Io)),
            Err(Error::Io)
        );
        assert_eq!(
            read_run(journal, uid).unwrap().unwrap().phase,
            UpdateRunPhase::Running
        );
        write_completed_run(journal, uid, &run, || {
            assert_eq!(
                read_run(journal, uid)?.unwrap().phase,
                UpdateRunPhase::Running
            );
            publish_journal(journal, uid, "backups", b"new current version")
        })
        .unwrap();
        assert_eq!(
            fs::read(journal.join("backups.json")).unwrap(),
            b"new current version"
        );
        assert_eq!(read_run(journal, uid).unwrap(), Some(run));
    }

    #[test]
    fn restored_receipt_prunes_and_refreshes_before_terminal_write() {
        let directory = tempfile::tempdir().unwrap();
        let journal = directory.path();
        fs::set_permissions(journal, fs::Permissions::from_mode(0o755)).unwrap();
        let uid = rustix::process::geteuid().as_raw();
        let mut run = UpdateRunRecord {
            format: 1,
            request_id: "12345678-1234-4234-8234-123456789abc".into(),
            manifest_sha256: "a".repeat(64),
            epoch: 128,
            baseline_sha256: "b".repeat(64),
            active_timers: [true, false],
            phase: UpdateRunPhase::Running,
        };
        write_run(journal, uid, &run).unwrap();
        run.phase = UpdateRunPhase::Restored;
        assert_eq!(
            write_completed_run(journal, uid, &run, || Err(Error::Io)),
            Err(Error::Io)
        );
        assert_eq!(
            read_run(journal, uid).unwrap().unwrap().phase,
            UpdateRunPhase::Running
        );
        let mut refreshed = false;
        write_completed_run(journal, uid, &run, || {
            refreshed = true;
            assert_eq!(
                read_run(journal, uid)?.unwrap().phase,
                UpdateRunPhase::Running
            );
            Ok(())
        })
        .unwrap();
        assert!(refreshed);
        assert_eq!(read_run(journal, uid).unwrap(), Some(run));
    }

    #[test]
    fn web_trial_busy_or_unknown_calls_inhibit_install() {
        let prefix = "/org/freedesktop/ModemManager1/Call/1";
        assert_eq!(calls_idle(b"No calls were found"), Ok(()));
        assert_eq!(
            calls_idle(format!("{prefix} incoming (terminated)").as_bytes()),
            Ok(())
        );
        for state in ["active", "ringing-in", "unknown"] {
            assert_eq!(
                calls_idle(format!("{prefix} incoming ({state})").as_bytes()),
                Err(Error::Busy)
            );
        }
        assert_eq!(calls_idle(b""), Err(Error::Busy));
    }
}
