// SPDX-License-Identifier: AGPL-3.0-only
//! Finite PID1 jobs, requested by the Owner or by rate-limited recovery of an
//! enabled policy with pending work; no shell or arbitrary units.
use super::*;
use futures_lite::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{io::Read, os::unix::fs::OpenOptionsExt, time::Duration};
use tokio::{sync::Mutex as AsyncMutex, time::timeout};
use zbus::zvariant::OwnedObjectPath;

const NAME: &str = "org.freedesktop.systemd1";
const PATH: &str = "/org/freedesktop/systemd1";
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
const RECONCILE: &str = "rustsimhub-forwarder-reconcile.service";
const STATUS: &str = "rustsimhub-forwarder-status.service";
const REPORT: &str = "/run/rustsimhub-forwarding/status.json";
const BUDGET: Duration = Duration::from_secs(8);
// The last delay repeats for as long as work is pending, so an outage longer than
// the quick attempts still ends without an Owner opening the console.
const AUTO_RECOVERY_BACKOFF_MS: [u64; 4] = [15_000, 60_000, 180_000, 300_000];
// Longer than the worker lease: a worker that starts and dies again keeps its
// lease for up to 30 seconds and must not look recovered.
const AUTO_RECOVERY_STABLE_MS: u64 = 60_000;
const AUTO_RECOVERY_POLL_INTERVAL: Duration = Duration::from_secs(5);
#[derive(Clone, Copy)]
enum Completion {
    Done,
    Failed,
}

struct RecoveryEpisode {
    generation: u64,
    binding: [u8; 32],
    line: u64,
    attempts: u8,
    last_event_ms: u64,
    healthy_since_ms: Option<u64>,
    confirmed_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecoveryDecision {
    Wait,
    Attempt(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RecoveryTick {
    Idle,
    Disabled,
    Busy,
    Healthy,
    Waiting,
    Recovered(u8),
    Failed(u8),
    Aborted,
}

struct RecoveryScheduler {
    backoff_ms: [u64; 4],
    episode: Option<RecoveryEpisode>,
}

fn backoff_delay(steps: &[u64; 4], attempts: u8) -> u64 {
    steps[usize::from(attempts).min(steps.len() - 1)]
}

impl RecoveryScheduler {
    fn new(backoff_ms: [u64; 4]) -> Self {
        Self {
            backoff_ms,
            episode: None,
        }
    }

    /// Attempts and timing of the current outage, for display only.
    fn report(&self, now_ms: u64, generation: u64, binding: Option<[u8; 32]>) -> Value {
        match &self.episode {
            Some(ep) if ep.generation == generation && Some(ep.binding) == binding => {
                let elapsed = now_ms.saturating_sub(ep.last_event_ms);
                json!({
                    "attempts": ep.attempts,
                    "observing": ep.healthy_since_ms.is_some(),
                    "last_attempt_seconds": (ep.attempts > 0).then_some(elapsed / 1000),
                    "next_attempt_seconds": ep.healthy_since_ms.is_none().then_some(
                        backoff_delay(&self.backoff_ms, ep.attempts).saturating_sub(elapsed).div_ceil(1000)),
                })
            }
            _ => Value::Null,
        }
    }

    fn poll(
        &mut self,
        now_ms: u64,
        generation: u64,
        binding: [u8; 32],
        line: u64,
        confirmed_at: Option<i64>,
    ) -> RecoveryDecision {
        if generation == 0 {
            return RecoveryDecision::Wait;
        }
        self.record_progress(confirmed_at);
        let ep = match &mut self.episode {
            Some(ep) if ep.generation == generation && ep.binding == binding && ep.line == line => {
                ep
            }
            _ => {
                self.episode = Some(RecoveryEpisode {
                    generation,
                    binding,
                    line,
                    attempts: 0,
                    last_event_ms: now_ms,
                    healthy_since_ms: None,
                    confirmed_at,
                });
                return RecoveryDecision::Wait;
            }
        };
        ep.healthy_since_ms = None;
        let delay = backoff_delay(&self.backoff_ms, ep.attempts);
        if now_ms.saturating_sub(ep.last_event_ms) < delay {
            return RecoveryDecision::Wait;
        }
        ep.attempts = ep.attempts.saturating_add(1);
        ep.last_event_ms = now_ms;
        RecoveryDecision::Attempt(ep.attempts)
    }

    /// A confirmed delivery since the outage began proves the exit works, so a
    /// single failing destination does not slow the others down.
    fn record_progress(&mut self, confirmed_at: Option<i64>) {
        if self
            .episode
            .as_ref()
            .is_some_and(|ep| confirmed_at > ep.confirmed_at)
        {
            self.episode = None;
        }
    }

    /// Starting a process is not a recovery. Only an uninterrupted healthy
    /// period clears the attempts; `poll` restarts that period.
    fn observe_healthy(&mut self, now_ms: u64, confirmed_at: Option<i64>) {
        self.record_progress(confirmed_at);
        if let Some(ep) = &mut self.episode {
            let since = *ep.healthy_since_ms.get_or_insert(now_ms);
            if now_ms.saturating_sub(since) >= AUTO_RECOVERY_STABLE_MS {
                self.episode = None;
            }
        }
    }

    fn reset(&mut self) {
        self.episode = None;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Reconcile,
    Status,
}
impl Action {
    pub fn from_command(command: &AuthCommand) -> Option<Self> {
        match command {
            AuthCommand::SetForwardingEnabled { .. }
            | AuthCommand::ForwardingConfigure { .. }
            | AuthCommand::ForwardingRecover { .. } => Some(Self::Reconcile),
            AuthCommand::ForwardingStatus { .. } => Some(Self::Status),
            _ => None,
        }
    }
    fn token<'a>(&self, command: &'a AuthCommand) -> &'a str {
        match command {
            AuthCommand::SetForwardingEnabled { token, .. }
            | AuthCommand::ForwardingConfigure { token, .. }
            | AuthCommand::ForwardingRecover { token, .. }
            | AuthCommand::ForwardingStatus { token } => token,
            _ => unreachable!("internal action must match a forwarding command"),
        }
    }
}
pub(super) struct Coordinator {
    slot: AsyncMutex<()>,
    units: [String; 2],
    report: PathBuf,
    recovery: Mutex<RecoveryScheduler>,
    #[cfg(test)]
    test: Option<TestContext>,
}
#[cfg(test)]
struct TestContext {
    connection: zbus::Connection,
    report: PathBuf,
    uid: u32,
    budget: Duration,
    poll_interval: Duration,
}
#[derive(Clone, PartialEq, Eq)]
struct Snapshot {
    binding: Binding,
    core: String,
    generation: u64,
    enabled: bool,
    configured: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    format: u16,
    boot_id: String,
    core_instance: String,
    generation: u64,
    binding_sha256: Option<[u8; 32]>,
    sample_uptime_ms: u64,
    state: String,
    process_state_verified: bool,
    worker_pid: Option<u32>,
    quick_test_route_ready: Option<bool>,
}
impl Snapshot {
    fn new(auth: &mut Auth, state: &mut Management, token: &str) -> Result<(Self, Value)> {
        let binding = denied(Binding::from_owner(auth, token))?;
        let mut value = state.status(binding.clone())?;
        value["owner_session_management"] = true.into();
        let snap = Self {
            binding,
            core: auth.observer_instance().to_owned(),
            generation: value["generation"].as_u64().ok_or(Error::Forbidden)?,
            enabled: value["enabled"].as_bool().ok_or(Error::Forbidden)?,
            configured: value["configured"].as_bool().ok_or(Error::Forbidden)?,
        };
        Ok((snap, value))
    }
    fn digest(&self) -> Result<Option<[u8; 32]>> {
        if !self.configured {
            return Ok(None);
        }
        Ok(Some(
            Sha256::digest(serde_json::to_vec(&self.binding).map_err(|_| Error::Forbidden)?).into(),
        ))
    }
}
impl Coordinator {
    pub fn production() -> Self {
        Self {
            slot: AsyncMutex::new(()),
            units: [RECONCILE.into(), STATUS.into()],
            report: REPORT.into(),
            recovery: Mutex::new(RecoveryScheduler::new(AUTO_RECOVERY_BACKOFF_MS)),
            #[cfg(test)]
            test: None,
        }
    }
    #[cfg(feature = "dev-fixtures")]
    pub(super) fn fixture(path: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Settings {
            reconcile: String,
            status: String,
            report: PathBuf,
        }
        let settings: Settings = read_owned(path, 0)?;
        let stem = settings
            .reconcile
            .strip_suffix("-reconcile.service")
            .ok_or(Error::Forbidden)?;
        let id = stem
            .strip_prefix("rustsimhub-forwarder-fixture-")
            .ok_or(Error::Forbidden)?;
        if id.len() != 36
            || !id.bytes().enumerate().all(|(i, c)| {
                if [8, 13, 18, 23].contains(&i) {
                    c == b'-'
                } else {
                    c.is_ascii_digit() || (b'a'..=b'f').contains(&c)
                }
            })
            || settings.status != format!("{stem}-status.service")
            || settings
                .report
                .file_name()
                .is_none_or(|p| p != "status.json")
            || settings
                .report
                .parent()
                .and_then(Path::file_name)
                .is_none_or(|p| p != "runtime")
            || settings.report.parent().and_then(Path::parent) != path.parent()
            || path.parent().and_then(Path::parent) != Some(Path::new("/run"))
            || path
                .parent()
                .and_then(Path::file_name)
                .and_then(|p| p.to_str())
                .is_none_or(|p| !p.starts_with("rsh-fwd-root-"))
        {
            return Err(Error::Forbidden);
        }
        Ok(Self {
            slot: AsyncMutex::new(()),
            units: [settings.reconcile, settings.status],
            report: settings.report,
            recovery: Mutex::new(RecoveryScheduler::new(AUTO_RECOVERY_BACKOFF_MS)),
            #[cfg(test)]
            test: None,
        })
    }
    async fn connection(&self) -> Result<zbus::Connection> {
        #[cfg(test)]
        if let Some(test) = &self.test {
            return Ok(test.connection.clone());
        }
        // Explicit system endpoint: ignore DBUS_SYSTEM_BUS_ADDRESS/session env.
        zbus::connection::Builder::address("unix:path=/run/dbus/system_bus_socket")
            .map_err(|_| Error::Io)?
            .max_queued(32)
            .method_timeout(Duration::from_secs(2))
            .build()
            .await
            .map_err(|_| Error::Io)
    }
    pub async fn request(
        &self,
        controller: &Controller,
        auth: Arc<Mutex<Auth>>,
        command: AuthCommand,
        action: Action,
    ) -> Result<Value> {
        let token = action.token(&command).to_owned();
        let request_id = match &command {
            AuthCommand::SetForwardingEnabled { request_id, .. }
            | AuthCommand::ForwardingConfigure { request_id, .. } => Some(request_id.clone()),
            _ => None,
        };
        let _slot = self.slot.try_lock().map_err(|_| Error::Busy)?;
        let state = controller.0.clone();
        let a = auth.clone();
        let t = token.clone();
        let before = tokio::task::spawn_blocking(move || {
            let mut a = a.try_lock().map_err(|_| Error::Busy)?;
            let mut s = state.try_lock().map_err(|_| Error::Busy)?;
            // Actual Auth and semantic checks and durable intent all precede
            // even connecting to the system bus. Root IPC needs these locks.
            s.dispatch(&mut a, command)?;
            Snapshot::new(&mut a, &mut s, &t).map(|(snap, _)| snap)
        })
        .await
        .map_err(|_| Error::Forbidden)??;
        let start = uptime()?;
        let job = timeout(self.budget(), async {
            let connection = self.connection().await?;
            job(
                &connection,
                &self.units[match action {
                    Action::Reconcile => 0,
                    Action::Status => 1,
                }],
            )
            .await
        })
        .await;
        let observation = match job {
            Ok(Ok(Completion::Done)) => {
                let path = self.report_path().to_owned();
                let uid = self.report_uid();
                tokio::task::spawn_blocking(move || read_report(&path, uid))
                    .await
                    .ok()
                    .and_then(std::result::Result::ok)
            }
            _ => None,
        };
        let outcome = match job {
            Ok(Ok(Completion::Done)) => "completed",
            Ok(Ok(Completion::Failed)) => "failed",
            _ => "unconfirmed", // A lost StartUnit reply is never retried.
        };
        let state = controller.0.clone();
        let auth_check = auth.clone();
        let token_check = token.clone();
        let before_check = before.clone();
        let mut value = tokio::task::spawn_blocking(move || {
            // The Root call is over: wait for the locks (each holder releases them without
            // awaiting) instead of reporting Busy, so Busy from this function always means
            // "nothing was dispatched or called" and a caller may retry it.
            let mut a = auth_check.lock().map_err(|_| Error::Io)?;
            let mut s = state.lock().map_err(|_| Error::Io)?;
            let (after, mut value) = Snapshot::new(&mut a, &mut s, &token_check)?;
            if before_check != after {
                return Err(Error::Forbidden);
            }
            value["service_management_api"] = true.into();
            value["quick_test_api"] = true.into();
            value["service_action"] = outcome.into();
            value["state"] = if after.enabled {
                "awaiting_service"
            } else {
                "stop_unconfirmed"
            }
            .into();
            if let Some(id) = request_id {
                value["request_id"] = id.into();
                value["configuration_applied"] = true.into();
            }
            if let Some(report) = observation {
                if verified(&after, &report, start, &boot()?, uptime()?)? {
                    value["state"] = report.state.into();
                    value["process_state_verified"] = true.into();
                    value["worker_pid"] = report.worker_pid.into();
                    value["delivery_api"] = after.enabled.into();
                    if !after.enabled {
                        if let Some(ready) = report.quick_test_route_ready {
                            value["quick_test_route_ready"] = ready.into();
                        }
                    }
                }
            }
            Ok(value)
        })
        .await
        .map_err(|_| Error::Forbidden)??;

        let digest = before.digest()?;
        let running = value["state"] == "running" && value["process_state_verified"] == true;
        let now = uptime()?;
        if let Ok(mut sched) = self.recovery.lock() {
            if !before.enabled || (running && action == Action::Reconcile) {
                sched.reset(); // The Owner turned it off, or started it explicitly.
            } else if running {
                sched.observe_healthy(now, value["last_confirmed_at"].as_i64());
            }
            value["recovery"] = sched.report(now, before.generation, digest);
        }
        Ok(value)
    }
    pub async fn run_recovery(&self, controller: &Controller, auth: Arc<Mutex<Auth>>) {
        let interval = self.poll_interval();
        loop {
            tokio::time::sleep(interval).await;
            let Ok(now_ms) = uptime() else {
                continue;
            };
            let _ = self.recovery_tick(controller, auth.clone(), now_ms).await;
        }
    }
    pub(super) async fn recovery_tick(
        &self,
        controller: &Controller,
        auth: Arc<Mutex<Auth>>,
        now_ms: u64,
    ) -> RecoveryTick {
        let Ok(_slot) = self.slot.try_lock() else {
            return RecoveryTick::Busy;
        };
        let state = controller.0.clone();
        let auth_check = auth.clone();
        let inspected = tokio::task::spawn_blocking(move || {
            let a = auth_check.try_lock().ok()?;
            let mut s = state.try_lock().ok()?;
            if !matches!(s.root_open(&a), Ok(true)) {
                return Some(Err(RecoveryTick::Idle));
            }
            if s.quick.is_some() {
                return Some(Err(RecoveryTick::Idle));
            }
            let q = s.queue.as_ref()?;
            let Ok(status) = q.status() else {
                return Some(Err(RecoveryTick::Idle));
            };
            if !status.enabled {
                return Some(Err(RecoveryTick::Disabled));
            }
            let Ok(binding) = q.current_binding(&a) else {
                return Some(Err(RecoveryTick::Idle));
            };
            let Ok(line) = s.reader.line_status() else {
                return Some(Err(RecoveryTick::Idle));
            };
            if line.status != rustsimhub_storage::LineStatus::Ready {
                return Some(Err(RecoveryTick::Idle));
            }
            let worker_alive = s
                .worker
                .as_ref()
                .and_then(|w| w.health_binding(&a).ok())
                .is_some_and(|(gen, _)| gen == status.generation);
            if worker_alive {
                return Some(Ok((None, status.last_confirmed_at)));
            }
            if !matches!(q.has_pending_work(&s.reader), Ok(true)) {
                return Some(Err(RecoveryTick::Idle));
            }
            let Ok(bytes) = serde_json::to_vec(&binding) else {
                return Some(Err(RecoveryTick::Idle));
            };
            let digest: [u8; 32] = Sha256::digest(&bytes).into();
            let snap = Snapshot {
                binding,
                core: a.observer_instance().to_owned(),
                generation: status.generation,
                enabled: true,
                configured: true,
            };
            Some(Ok((
                Some((snap, digest, line.line.0)),
                status.last_confirmed_at,
            )))
        })
        .await;
        let ((before, digest, line_epoch), confirmed_at) = match inspected {
            Ok(Some(Ok((Some(work), confirmed_at)))) => (work, confirmed_at),
            Ok(Some(Ok((None, confirmed_at)))) => {
                if let Ok(mut sched) = self.recovery.lock() {
                    sched.observe_healthy(now_ms, confirmed_at);
                }
                return RecoveryTick::Healthy;
            }
            // A busy lock, missing SIM or transient read error keeps the
            // current backoff. Only an observed disable clears it here.
            Ok(Some(Err(RecoveryTick::Disabled))) => {
                if let Ok(mut sched) = self.recovery.lock() {
                    sched.reset();
                }
                return RecoveryTick::Idle;
            }
            Ok(Some(Err(RecoveryTick::Idle))) => return RecoveryTick::Idle,
            _ => return RecoveryTick::Busy,
        };
        let decision = self
            .recovery
            .lock()
            .map(|mut sched| {
                sched.poll(now_ms, before.generation, digest, line_epoch, confirmed_at)
            })
            .unwrap_or(RecoveryDecision::Wait);
        let attempt = match decision {
            RecoveryDecision::Wait => return RecoveryTick::Waiting,
            RecoveryDecision::Attempt(n) => n,
        };
        let Ok(start) = uptime() else {
            return RecoveryTick::Failed(attempt);
        };
        // Never clear `self.worker`: supervisor::reconcile keeps any healthy
        // process/lease intact and uses Retire (marking in_flight -> Unknown)
        // only when the worker is confirmed dead or stale.
        let rec_job = timeout(self.budget(), async {
            let connection = self.connection().await?;
            job(&connection, &self.units[0]).await
        })
        .await;
        let observation = match rec_job {
            Ok(Ok(Completion::Done)) => {
                let path = self.report_path().to_owned();
                let uid = self.report_uid();
                tokio::task::spawn_blocking(move || read_report(&path, uid))
                    .await
                    .ok()
                    .and_then(std::result::Result::ok)
            }
            _ => None,
        };
        let state = controller.0.clone();
        let before_check = before.clone();
        // The attempt stays counted whatever the outcome: later ticks clear it
        // after a stable period, a confirmed delivery or a changed policy/SIM.
        tokio::task::spawn_blocking(move || -> RecoveryTick {
            let Ok(a) = auth.lock() else {
                return RecoveryTick::Failed(attempt);
            };
            let Ok(mut s) = state.lock() else {
                return RecoveryTick::Failed(attempt);
            };
            if !matches!(s.root_open(&a), Ok(true)) || s.quick.is_some() {
                return RecoveryTick::Aborted;
            }
            let Some(q) = s.queue.as_ref() else {
                return RecoveryTick::Aborted;
            };
            let Ok(status) = q.status() else {
                return RecoveryTick::Aborted;
            };
            let Ok(binding) = q.current_binding(&a) else {
                return RecoveryTick::Aborted;
            };
            let Ok(line) = s.reader.line_status() else {
                return RecoveryTick::Aborted;
            };
            if !status.enabled
                || status.generation != before_check.generation
                || binding != before_check.binding
                || line.status != rustsimhub_storage::LineStatus::Ready
                || line.line.0 != line_epoch
            {
                return RecoveryTick::Aborted;
            }
            let after = Snapshot {
                binding,
                core: a.observer_instance().to_owned(),
                generation: status.generation,
                enabled: true,
                configured: true,
            };
            if let Some(report) = observation {
                if let (Ok(boot_id), Ok(now)) = (boot(), uptime()) {
                    if matches!(verified(&after, &report, start, &boot_id, now), Ok(true)) {
                        return RecoveryTick::Recovered(attempt);
                    }
                }
            }
            RecoveryTick::Failed(attempt)
        })
        .await
        .unwrap_or(RecoveryTick::Failed(attempt))
    }
    pub(super) async fn cleanup_probe(
        &self,
        controller: &Controller,
        auth: Arc<Mutex<Auth>>,
        id: &str,
    ) -> Result<bool> {
        let _slot = timeout(self.budget(), self.slot.lock())
            .await
            .map_err(|_| Error::Busy)?;
        let state = controller.0.clone();
        let id = id.to_owned();
        let snapshot = tokio::task::spawn_blocking(move || {
            // This runs once per probe. Wait for a page poll to release the locks:
            // skipping it would leave a completed stop unverified and keep update
            // health Busy. Both are released again before the Root call.
            let a = auth.lock().map_err(|_| Error::Io)?;
            let s = state.lock().map_err(|_| Error::Io)?;
            if s.quick.as_deref() != Some(id.as_str()) {
                return Err(Error::Forbidden);
            }
            let q = s.queue.as_ref().ok_or(Error::Forbidden)?;
            let status = denied(q.status())?;
            if q.probe_active() || status.enabled {
                return Err(Error::Forbidden);
            }
            Ok(Snapshot {
                binding: denied(q.current_binding(&a))?,
                core: a.observer_instance().to_owned(),
                generation: status.generation,
                enabled: false,
                configured: true,
            })
        })
        .await
        .ok()
        .and_then(std::result::Result::ok);
        let start = uptime()?;
        // No Owner token is needed to finish an already-admitted probe. This
        // fixed Root unit reads current Core authority; it cannot force ON.
        let outcome = timeout(self.budget(), async {
            let connection = self.connection().await?;
            job(&connection, &self.units[0]).await
        })
        .await;
        if !matches!(outcome, Ok(Ok(Completion::Done))) {
            return Ok(false);
        }
        let path = self.report_path().to_owned();
        let uid = self.report_uid();
        let report = tokio::task::spawn_blocking(move || read_report(&path, uid))
            .await
            .map_err(|_| Error::Io)??;
        let Some(snapshot) = snapshot else {
            return Ok(false);
        };
        verified(&snapshot, &report, start, &boot()?, uptime()?)
    }
    fn report_path(&self) -> &Path {
        #[cfg(test)]
        if let Some(test) = &self.test {
            return &test.report;
        }
        &self.report
    }
    fn report_uid(&self) -> u32 {
        #[cfg(test)]
        if let Some(test) = &self.test {
            return test.uid;
        }
        0
    }
    fn budget(&self) -> Duration {
        #[cfg(test)]
        if let Some(test) = &self.test {
            return test.budget;
        }
        BUDGET
    }
    fn poll_interval(&self) -> Duration {
        #[cfg(test)]
        if let Some(test) = &self.test {
            return test.poll_interval;
        }
        AUTO_RECOVERY_POLL_INTERVAL
    }
}
async fn job(c: &zbus::Connection, unit: &str) -> Result<Completion> {
    let bus = zbus::fdo::DBusProxy::new(c).await.map_err(|_| Error::Io)?;
    let name = zbus::names::BusName::try_from(NAME).map_err(|_| Error::Io)?;
    let owner = bus
        .get_name_owner(name.clone())
        .await
        .map_err(|_| Error::Io)?;
    let manager = zbus::Proxy::new(c, owner.as_str(), PATH, MANAGER)
        .await
        .map_err(|_| Error::Io)?;
    // Subscribe before admission, including the signal stream, so very short
    // jobs cannot finish in a lost-signal gap. No interactive authorization.
    let mut signals = manager
        .receive_signal_with_args("JobRemoved", &[(2, unit)])
        .await
        .map_err(|_| Error::Io)?;
    manager
        .call::<_, _, ()>("Subscribe", &())
        .await
        .map_err(|_| Error::Io)?;
    let path: OwnedObjectPath = manager
        .call("StartUnit", &(unit, "fail"))
        .await
        .map_err(|_| Error::Io)?;
    let id = job_id(path.as_str()).ok_or(Error::Io)?;
    // Filtered and bounded. Ignore unrelated completions without accepting a
    // unit name or path supplied by the browser. Never retry StartUnit.
    for _ in 0..32 {
        let message = signals.next().await.ok_or(Error::Io)?;
        let (got_id, got_path, got_unit, result): (u32, OwnedObjectPath, String, String) =
            message.body().deserialize().map_err(|_| Error::Io)?;
        if got_path == path && got_id == id && got_unit == unit {
            if bus.get_name_owner(name).await.map_err(|_| Error::Io)? != owner {
                return Err(Error::Io);
            }
            return Ok(if result == "done" {
                Completion::Done
            } else {
                Completion::Failed
            });
        }
    }
    Err(Error::Io)
}
fn job_id(path: &str) -> Option<u32> {
    let id = path.strip_prefix("/org/freedesktop/systemd1/job/")?;
    let n = id.parse::<u32>().ok()?;
    (n > 0 && n.to_string() == id).then_some(n)
}
fn boot() -> Result<String> {
    let s = fs::read_to_string("/proc/sys/kernel/random/boot_id").map_err(|_| Error::Io)?;
    Ok(s.trim().to_owned())
}
fn uptime() -> Result<u64> {
    let t = rustix::time::clock_gettime(rustix::time::ClockId::Boottime);
    Ok(u64::try_from(t.tv_sec)
        .map_err(|_| Error::Io)?
        .saturating_mul(1000)
        + u64::try_from(t.tv_nsec).map_err(|_| Error::Io)? / 1_000_000)
}
fn read_report(path: &Path, uid: u32) -> Result<Report> {
    read_owned(path, uid)
}
fn read_owned<T: serde::de::DeserializeOwned>(path: &Path, uid: u32) -> Result<T> {
    let dir = fs::symlink_metadata(path.parent().ok_or(Error::Io)?).map_err(|_| Error::Io)?;
    if !path.is_absolute() || !dir.is_dir() || dir.uid() != uid || dir.mode() & 0o022 != 0 {
        return Err(Error::Forbidden);
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
        .map_err(|_| Error::Io)?;
    let meta = file.metadata().map_err(|_| Error::Io)?;
    if !meta.is_file()
        || meta.uid() != uid
        || meta.mode() & 0o777 != 0o640
        || meta.nlink() != 1
        || meta.len() > 8192
    {
        return Err(Error::Forbidden);
    }
    let mut bytes = Vec::new();
    file.take(8193)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Io)?;
    if bytes.len() > 8192 {
        return Err(Error::Forbidden);
    }
    serde_json::from_slice(&bytes).map_err(|_| Error::Forbidden)
}
fn verified(s: &Snapshot, r: &Report, start: u64, boot: &str, now: u64) -> Result<bool> {
    Ok(r.format == 1
        && r.boot_id == boot
        && r.core_instance == s.core
        && r.generation == s.generation
        && r.binding_sha256 == s.digest()?
        && r.sample_uptime_ms >= start
        && r.sample_uptime_ms <= now
        && now.saturating_sub(r.sample_uptime_ms) <= 10_000
        && r.process_state_verified
        && if s.enabled {
            r.state == "running" && r.worker_pid.is_some_and(|p| p > 1)
        } else {
            r.state == "disabled" && r.worker_pid.is_none()
        })
}
#[cfg(test)]
mod tests;
