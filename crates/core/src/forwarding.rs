// SPDX-License-Identifier: AGPL-3.0-only
//! Core-owned, on-demand management. Passive by default; explicit management
//! mode invokes finite Root jobs. No forwarding loop or startup poller in Core.
use rustsimhub_auth::{Auth, Error};
use rustsimhub_forwarder::{Binding, Policy, PolicyEdit, Queue};
use rustsimhub_storage::Handle;
use rustsimhub_wire::AuthCommand;
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

type Result<T> = rustsimhub_auth::Result<T>;
pub(crate) mod ipc;
mod quick;
mod service;
mod update_health;
fn denied<T>(result: rustsimhub_forwarder::Result<T>) -> Result<T> {
    result.map_err(|_| Error::Forbidden)
}

#[derive(Clone)]
pub(crate) struct Controller(Arc<Mutex<Management>>, Option<Arc<service::Coordinator>>);
struct Management {
    // Parent is the already-private business state directory, not a browser path.
    directory: PathBuf,
    reader: Handle,
    queue: Option<Queue>,
    worker: Option<ipc::Session>,
    quick: Option<String>,
    quick_stop: Option<(String, bool)>,
}
#[derive(Default)]
pub(crate) struct NoticeSnapshot {
    pub enabled: bool,
    pub targets: Vec<(String, String)>,
    pub state: Option<rustsimhub_forwarder::State>,
    pub available: bool,
}
impl Controller {
    /// Does not create files, start a task, read SMS or touch an interface.
    pub fn new(state: &Path, reader: Handle) -> Self {
        Self(
            Arc::new(Mutex::new(Management {
                directory: state.join("forwarding"),
                reader,
                queue: None,
                worker: None,
                quick: None,
                quick_stop: None,
            })),
            None,
        )
    }
    pub fn with_service_management(mut self) -> Self {
        self.1 = Some(Arc::new(service::Coordinator::production()));
        self
    }
    pub fn service_management(&self) -> bool {
        self.1.is_some()
    }
    /// Called only with the current NAS page and verified SIM epoch. A busy
    /// queue means no evidence this round; it cannot block read sync.
    pub(crate) fn nas_delivery(
        &self,
        auth: &Auth,
        epoch: u64,
        ids: Vec<(String, String)>,
    ) -> Option<Value> {
        let state = self.0.try_lock().ok()?;
        // Never reopen a queue for telemetry. A reopen can recover
        // in-flight jobs. Nor may a replaced owner inherit prior receipts.
        let q = state.queue.as_ref()?;
        q.current_binding(auth).ok()?;
        let mut counts = serde_json::Map::new();
        for (alias, id) in ids.into_iter().take(32) {
            if let Ok(Some(result)) = q.sms_delivery_totals(&id, epoch) {
                counts.insert(alias, json!(result));
            }
        }
        Some(Value::Object(counts))
    }
    pub(crate) fn sim_delivery_times(&self, auth: &Auth) -> Option<Vec<(String, i64, i64)>> {
        let mut state = self.0.try_lock().ok()?;
        if state.queue.is_none() {
            // open_current never creates a queue or starts a worker.
            state.queue = Some(Queue::open_current(&state.directory, auth).ok()?);
        }
        let q = state.queue.as_ref()?;
        q.current_binding(auth).ok()?;
        q.sim_delivery_times().ok()
    }
    pub(crate) fn sms_receipts(&self, ids: &[String]) -> Vec<(String, bool, bool)> {
        let Ok(state) = self.0.try_lock() else {
            return vec![];
        };
        let Some(q) = state.queue.as_ref() else {
            return vec![];
        };
        ids.iter()
            .filter_map(|id| {
                q.sms_delivery(id)
                    .ok()
                    .map(|(ok, pending)| (id.clone(), ok, pending))
            })
            .collect()
    }
    pub(crate) fn notice_snapshot(
        &self,
        auth: &Auth,
        lookup: Option<(&str, &str, &str)>,
    ) -> NoticeSnapshot {
        let Ok(mut state) = self.0.try_lock() else {
            return NoticeSnapshot::default();
        };
        if state.queue.is_none() {
            match fs::symlink_metadata(&state.directory) {
                Ok(_) => match Queue::open_current(&state.directory, auth) {
                    Ok(queue) => state.queue = Some(queue),
                    Err(_) => return NoticeSnapshot::default(),
                },
                Err(err) => {
                    return NoticeSnapshot {
                        available: err.kind() == std::io::ErrorKind::NotFound,
                        ..NoticeSnapshot::default()
                    }
                }
            }
        }
        let Some(queue) = state.queue.as_ref() else {
            return NoticeSnapshot::default();
        };
        let Ok((enabled, targets)) = queue.notice_targets_current(auth) else {
            return NoticeSnapshot::default();
        };
        let receipt = lookup.and_then(|(id, target, prefix)| {
            queue
                .notice_state_current(auth, id, target, prefix)
                .ok()
                .flatten()
        });
        NoticeSnapshot {
            enabled,
            targets,
            state: receipt,
            available: true,
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn enqueue_prepaid_notice(
        &self,
        auth: &Auth,
        target_id: &str,
        dedup_key: &str,
        line: rustsimhub_domain::LineEpoch,
        title: &str,
        text: &str,
        event: &str,
    ) -> std::result::Result<String, &'static str> {
        let mut state = self.0.try_lock().map_err(|_| "forwarding_busy")?;
        if state.queue.is_none() {
            match fs::symlink_metadata(&state.directory) {
                Ok(_) => {
                    let queue = Queue::open_current(&state.directory, auth)
                        .map_err(|_| "forwarding_unavailable")?;
                    state.queue = Some(queue);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err("forwarding_not_configured");
                }
                Err(_) => return Err("forwarding_unavailable"),
            }
        }
        let queue = state.queue.as_mut().ok_or("forwarding_unavailable")?;
        let mut b = [0u8; 16];
        getrandom::fill(&mut b).map_err(|_| "forwarding_unavailable")?;
        b[6] = (b[6] & 0x0f) | 0x40;
        b[8] = (b[8] & 0x3f) | 0x80;
        let hex: String = b.iter().map(|v| format!("{v:02x}")).collect();
        let request_id = format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        );
        match queue.enqueue_notice_current(
            auth,
            &request_id,
            dedup_key,
            target_id,
            line,
            title,
            text,
            event,
        ) {
            Ok(receipt) => Ok(receipt.id),
            Err(rustsimhub_forwarder::Error::Disabled) => Err("forwarding_disabled"),
            Err(rustsimhub_forwarder::Error::Invalid) => Err("target_unavailable"),
            Err(rustsimhub_forwarder::Error::Full) => Err("queue_full"),
            Err(_) => Err("forwarding_failed"),
        }
    }
    pub(crate) fn cancel_prepaid_notices(&self, auth: &Auth, prefix: &str) {
        let _ = self.cancel_prepaid_config_notices(auth, prefix, None);
    }
    pub(crate) fn cancel_prepaid_config_notices(
        &self,
        auth: &Auth,
        daily: &str,
        reset: Option<&str>,
    ) -> Result<()> {
        let mut state = self.0.try_lock().map_err(|_| Error::Busy)?;
        if state.queue.is_none() {
            match fs::symlink_metadata(&state.directory) {
                Ok(_) => state.queue = Some(denied(Queue::open_current(&state.directory, auth))?),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(_) => return Err(Error::Storage),
            }
        }
        let queue = state.queue.as_mut().ok_or(Error::Storage)?;
        queue
            .cancel_notice_prefixes_current(auth, daily, reset)
            .map_err(|_| Error::Storage)?;
        Ok(())
    }
    /// Failed and unconfirmed deliveries by line. Codes and counts only.
    pub(crate) fn delivery_issues(&self, auth: &Auth) -> Result<Vec<rustsimhub_forwarder::Issue>> {
        let mut state = self.0.try_lock().map_err(|_| Error::Busy)?;
        if state.queue.is_none() {
            match fs::symlink_metadata(&state.directory) {
                Ok(_) => state.queue = Some(denied(Queue::open_current(&state.directory, auth))?),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
                Err(_) => return Err(Error::Storage),
            }
        }
        denied(
            state
                .queue
                .as_ref()
                .ok_or(Error::Storage)?
                .issues_current(auth),
        )
    }
    pub async fn run_recovery(&self, auth: Arc<Mutex<Auth>>) {
        if let Some(coordinator) = self.1.as_ref() {
            coordinator.run_recovery(self, auth).await;
        }
    }
    #[cfg(feature = "dev-fixtures")]
    pub(crate) fn with_fixture_management(mut self, path: &Path) -> Result<Self> {
        self.1 = Some(Arc::new(service::Coordinator::fixture(path)?));
        Ok(self)
    }
    pub async fn request(&self, auth: Arc<Mutex<Auth>>, command: AuthCommand) -> Result<Value> {
        if let AuthCommand::ForwardingQuickTest {
            token,
            expected_generation,
            request_id,
            target_id,
        } = command
        {
            return quick::start(
                self,
                auth,
                token,
                expected_generation,
                request_id,
                target_id,
            )
            .await;
        }
        if let Some(coordinator) = self.1.as_ref() {
            if let Some(action) = service::Action::from_command(&command) {
                return coordinator.request(self, auth, command, action).await;
            }
        }
        self.passive_request(auth, command).await
    }
    async fn passive_request(&self, auth: Arc<Mutex<Auth>>, command: AuthCommand) -> Result<Value> {
        let state = self.0.clone();
        tokio::task::spawn_blocking(move || {
            // All control/queue operations use the SAME order. Never block the
            // async executor or wait on a mutex held by an HTTP request.
            let mut auth = auth.try_lock().map_err(|_| Error::Busy)?;
            let mut state = state.try_lock().map_err(|_| Error::Busy)?;
            state.dispatch(&mut auth, command)
        })
        .await
        .map_err(|_| Error::Forbidden)?
    }
}
impl Management {
    fn existing(&mut self, binding: Binding) -> Result<Option<&mut Queue>> {
        if self.queue.is_none() {
            match fs::symlink_metadata(&self.directory) {
                Ok(_) => self.queue = Some(denied(Queue::open(&self.directory, binding.clone()))?),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(_) => return Err(Error::Forbidden),
            }
        }
        if let Some(q) = self.queue.as_ref() {
            // Includes generations after Owner recovery. Never adopt old jobs.
            denied(q.require_binding(&binding))?;
        }
        Ok(self.queue.as_mut())
    }
    fn create(&mut self, binding: Binding) -> Result<&mut Queue> {
        if self.existing(binding.clone())?.is_none() {
            let parent = self.directory.parent().ok_or(Error::Forbidden)?;
            let m = fs::symlink_metadata(parent).map_err(|_| Error::Forbidden)?;
            if !m.is_dir()
                || m.uid() != rustix::process::geteuid().as_raw()
                || m.mode() & 0o777 != 0o700
            {
                return Err(Error::Forbidden);
            }
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&self.directory)
                .map_err(|_| Error::Forbidden)?;
            self.queue = Some(denied(Queue::open(&self.directory, binding))?);
        }
        self.queue.as_mut().ok_or(Error::Forbidden)
    }
    fn status(&mut self, binding: Binding) -> Result<Value> {
        let history_realm = binding.realm.clone();
        let mut value = match self.existing(binding)? {
            Some(q) => {
                let mut v =
                    serde_json::to_value(denied(q.status())?).map_err(|_| Error::Forbidden)?;
                v["configured"] = true.into();
                v
            }
            None => json!({"configured":false,"enabled":false,"generation":0,
                "queued":0,"in_flight":0,"unknown":0,"failed":0,"process_state_verified":false}),
        };
        // Intent is deliberately separate from observed service/process state.
        value["available"] = true.into();
        value["restore_rules_available"] = self
            .directory
            .parent()
            .is_some_and(|p| p.join("restore-rules.json").is_file())
            .into();
        value["configuration_api"] = true.into();
        value["email_revision"] = serde_json::to_value(rustsimhub_forwarder::email_revision())
            .map_err(|_| Error::Forbidden)?;
        value["rules_revision"] = rustsimhub_forwarder::RULES_REVISION.into();
        value["missed_call_supported"] = true.into();
        value["history_api"] = true.into();
        value["history_revision"] = 2.into();
        value["history_realm"] = history_realm.into();
        value["retained_credentials_api"] = true.into();
        value["request_receipt_api"] = true.into();
        value["synthetic_test_api"] = true.into();
        value["quick_test_api"] = false.into();
        value["quick_test_active"] = self.quick.is_some().into();
        value["delivery_api"] = false.into();
        value["state"] = if value["enabled"] == true {
            "awaiting_service"
        } else {
            "disabled_unverified"
        }
        .into();
        Ok(value)
    }
    fn dispatch(&mut self, auth: &mut Auth, command: AuthCommand) -> Result<Value> {
        if self.quick.is_some()
            && matches!(
                command,
                AuthCommand::SetForwardingEnabled { .. }
                    | AuthCommand::ForwardingRecover { .. }
                    | AuthCommand::ForwardingConfigure { .. }
                    | AuthCommand::ForwardingTest { .. }
                    | AuthCommand::ForwardingPrune { .. }
                    | AuthCommand::ForwardingHistoryPrepare { .. }
                    | AuthCommand::ForwardingHistoryCommit { .. }
                    | AuthCommand::ForwardingHistoryCancel { .. }
                    | AuthCommand::ForwardingHistoryArchive { .. }
            )
        {
            return Err(Error::Busy);
        }
        Ok(match command {
            AuthCommand::SetForwardingEnabled {
                token,
                expected_generation,
                request_id,
                enabled,
            } => {
                let b = denied(Binding::from_owner(auth, &token))?;
                let exists = self.existing(b.clone())?.is_some();
                if !exists && (enabled || expected_generation != 0) {
                    return Err(Error::InvalidInput);
                }
                let reader = self.reader.clone();
                let applied = denied(self.create(b.clone())?.set_enabled_owner(
                    auth,
                    &reader,
                    &token,
                    expected_generation,
                    &request_id,
                    enabled,
                ))?;
                if self
                    .worker
                    .as_ref()
                    .is_some_and(|s| s.generation != applied)
                {
                    self.worker = None;
                }
                self.status(b)?
            }
            AuthCommand::ForwardingStatus { token } => {
                let b = denied(Binding::from_owner(auth, &token))?;
                let mut value = self.status(b.clone())?;
                denied(b.check_current(auth))?;
                value["owner_session_management"] = true.into();
                value
            }
            AuthCommand::ForwardingRecover {
                token,
                expected_generation,
            } => {
                let b = denied(Binding::from_owner(auth, &token))?;
                let q = self.existing(b.clone())?.ok_or(Error::Forbidden)?;
                let status = denied(q.status())?;
                if !status.enabled || status.generation != expected_generation {
                    return Err(Error::Forbidden);
                }
                denied(b.check_current(auth))?;
                // Never drop `self.worker` directly: supervisor::reconcile
                // inspects the live process first, keeps a healthy lease intact,
                // and calls Retire (preserving State::Unknown for any in-flight
                // claim) only when the worker is confirmed stale or dead.
                let mut value = self.status(b)?;
                value["owner_session_management"] = true.into();
                value
            }
            AuthCommand::ForwardingRules { token } => {
                let b = denied(Binding::from_owner(auth, &token))?;
                let (view, generation) = match self.existing(b.clone())? {
                    Some(q) => (denied(q.policy_view())?, denied(q.status())?.generation),
                    None => (Policy::default().view(), 0),
                };
                denied(b.check_current(auth))?;
                let mut value = serde_json::to_value(view).map_err(|_| Error::Forbidden)?;
                value["generation"] = generation.into();
                value
            }
            AuthCommand::ForwardingRequest { token, request_id } => {
                let b = denied(Binding::from_owner(auth, &token))?;
                let (generation, applied) = match self.existing(b.clone())? {
                    Some(q) => (
                        denied(q.status())?.generation,
                        denied(q.configuration_receipt(&b, &request_id))?,
                    ),
                    None => (0, None),
                };
                denied(b.check_current(auth))?;
                json!({"request_id":request_id,"known":applied.is_some(),"applied_generation":applied,
                    "current_generation":generation,"not_found_is_not_proof":true})
            }
            AuthCommand::ForwardingTest {
                token,
                expected_generation,
                request_id,
                target_id,
            } => {
                let b = denied(Binding::from_owner(auth, &token))?;
                let reader = self.reader.clone();
                let q = self.existing(b.clone())?.ok_or(Error::Forbidden)?;
                let receipt = denied(q.test_owner(
                    auth,
                    &reader,
                    &token,
                    expected_generation,
                    &request_id,
                    &target_id,
                ))?;
                denied(b.check_current(auth))?;
                json!({"request_id":request_id,"accepted":true,"synthetic":true,"receipt":receipt})
            }
            AuthCommand::ForwardingTestRequest { token, request_id } => {
                let b = denied(Binding::from_owner(auth, &token))?;
                let receipt = match self.existing(b.clone())? {
                    Some(q) => denied(q.test_receipt(&b, &request_id))?,
                    None => None,
                };
                denied(b.check_current(auth))?;
                json!({"request_id":request_id,"known":receipt.is_some(),"receipt":receipt,"not_found_is_not_proof":true,
                    "quick_active":self.quick.as_deref()==Some(request_id.as_str()),
                    "automatic_stop_verified":self.quick_stop.as_ref().filter(|(id,_)|id==&request_id).map(|(_,verified)|*verified)})
            }
            AuthCommand::ForwardingConfigure {
                token,
                expected_generation,
                request_id,
                policy,
            } => {
                let b = denied(Binding::from_owner(auth, &token))?;
                let restore = policy == json!({"restore_snapshot":true});
                let staged = self
                    .directory
                    .parent()
                    .ok_or(Error::Storage)?
                    .join("restore-rules.json");
                let edit: PolicyEdit = if restore {
                    let data = rustsimhub_auth::read_private(&staged, 128 * 1024)
                        .map_err(|_| Error::Storage)?;
                    let saved = serde_json::from_slice(&data).map_err(|_| Error::InvalidInput)?;
                    let queue = self.existing(b.clone())?.ok_or(Error::Forbidden)?;
                    denied(queue.restore_rules(&b, saved))?
                } else {
                    serde_json::from_value(policy).map_err(|_| Error::InvalidInput)?
                };
                // All semantic/Owner validation precedes filesystem creation.
                let policy = match self.existing(b.clone())? {
                    Some(q) => denied(q.resolve_policy_edit(&b, edit))?,
                    None => {
                        if expected_generation != 0 {
                            return Err(Error::Forbidden);
                        }
                        denied(edit.resolve(Policy::default()))?
                    }
                };
                let reader = self.reader.clone();
                let applied = denied(self.create(b.clone())?.configure_owner(
                    auth,
                    &reader,
                    &token,
                    expected_generation,
                    &request_id,
                    policy,
                ))?;
                if restore {
                    let _ = fs::remove_file(&staged);
                }
                // An exact lost-response retry must NOT revoke the already
                // current worker. An actual new generation always does.
                if self
                    .worker
                    .as_ref()
                    .is_some_and(|s| s.generation != applied)
                {
                    self.worker = None;
                }
                self.status(b)?
            }
            AuthCommand::ForwardingReceipts {
                token,
                after,
                limit,
            } => {
                let b = denied(Binding::from_owner(auth, &token))?;
                let after = sequence(&after)?;
                if !(1..=32).contains(&limit) {
                    return Err(Error::InvalidInput);
                }
                let page = match self.existing(b.clone())? {
                    Some(q) => denied(q.receipts(after, limit))?,
                    None => vec![],
                };
                denied(b.check_current(auth))?;
                json!({"receipts":page})
            }
            AuthCommand::ForwardingRecentReceipts {
                token,
                before,
                limit,
            } => {
                let b = denied(Binding::from_owner(auth, &token))?;
                let before = before.as_deref().map(sequence).transpose()?;
                if before == Some(0) || !(1..=32).contains(&limit) {
                    return Err(Error::InvalidInput);
                }
                let page = match self.existing(b.clone())? {
                    Some(q) => denied(q.recent_receipts(before, limit))?,
                    None => vec![],
                };
                denied(b.check_current(auth))?;
                json!({"receipts":page})
            }
            AuthCommand::ForwardingLogPage {
                token,
                before,
                limit,
                filter,
            } => {
                let binding = denied(Binding::from_owner(auth, &token))?;
                let filter = serde_json::from_value(filter).map_err(|_| Error::InvalidInput)?;
                let before = before.as_deref().map(sequence).transpose()?;
                let value = match self.existing(binding.clone())? {
                    Some(queue) => {
                        serde_json::to_value(denied(queue.log_page(filter, before, limit))?)
                            .map_err(|_| Error::InvalidInput)?
                    }
                    None => json!({"records":[],"through":"0","removable":0}),
                };
                denied(binding.check_current(auth))?;
                value
            }
            AuthCommand::ForwardingLogClear {
                token,
                through,
                only,
                filter,
            } => {
                let binding = denied(Binding::from_owner(auth, &token))?;
                let filter = serde_json::from_value(filter).map_err(|_| Error::InvalidInput)?;
                let through = sequence(&through)?;
                let only = only.as_deref().map(sequence).transpose()?;
                let queue = self.existing(binding.clone())?.ok_or(Error::Forbidden)?;
                let changed = denied(queue.clear_log(&binding, filter, through, only))?;
                denied(binding.check_current(auth))?;
                json!({"changed":changed})
            }
            AuthCommand::ForwardingPrune {
                token,
                generation,
                through,
            } => {
                let b = denied(Binding::from_owner(auth, &token))?;
                let through = sequence(&through)?;
                let q = self.existing(b.clone())?.ok_or(Error::Forbidden)?;
                let pruned = q
                    .prune_terminal(&b, generation, through, |ids| {
                        crate::status_led::persist_confirmed_sms(ids)
                            .map_err(|_| rustsimhub_forwarder::Error::Busy)
                    })
                    .map_err(|e| match e {
                        rustsimhub_forwarder::Error::Busy => Error::Busy,
                        _ => Error::Forbidden,
                    })?;
                denied(b.check_current(auth))?;
                json!({"pruned":pruned,"unknown_preserved":true})
            }
            AuthCommand::ForwardingHistoryPrepare {
                token,
                expected_generation,
                request_id,
                range,
            } => {
                let binding = denied(Binding::from_owner(auth, &token))?;
                let range = serde_json::from_value(range).map_err(|_| Error::InvalidInput)?;
                let reader = self.reader.clone();
                let q = self.existing(binding)?.ok_or(Error::Forbidden)?;
                let receipt = denied(q.prepare_history_owner(
                    auth,
                    &reader,
                    &token,
                    expected_generation,
                    &request_id,
                    range,
                ))?;
                serde_json::to_value(receipt).map_err(|_| Error::Forbidden)?
            }
            AuthCommand::ForwardingHistoryCommit {
                token,
                expected_generation,
                request_id,
                confirmation_id,
                accept_full_text,
            } => {
                let binding = denied(Binding::from_owner(auth, &token))?;
                let reader = self.reader.clone();
                let q = self.existing(binding)?.ok_or(Error::Forbidden)?;
                let receipt = denied(q.commit_history_owner(
                    auth,
                    &reader,
                    &token,
                    expected_generation,
                    (&request_id, &confirmation_id),
                    accept_full_text,
                ))?;
                serde_json::to_value(receipt).map_err(|_| Error::Forbidden)?
            }
            AuthCommand::ForwardingHistoryCancel {
                token,
                request_id,
                confirmation_id,
            } => {
                let binding = denied(Binding::from_owner(auth, &token))?;
                let q = self.existing(binding)?.ok_or(Error::Forbidden)?;
                let receipt =
                    denied(q.cancel_history_owner(auth, &token, &request_id, &confirmation_id))?;
                serde_json::to_value(receipt).map_err(|_| Error::Forbidden)?
            }
            AuthCommand::ForwardingHistoryArchive {
                token,
                expected_generation,
                request_id,
                confirmation_id,
            } => {
                let binding = denied(Binding::from_owner(auth, &token))?;
                let q = self.existing(binding)?.ok_or(Error::Forbidden)?;
                denied(q.archive_history_owner(
                    auth,
                    &token,
                    expected_generation,
                    &request_id,
                    &confirmation_id,
                ))?;
                json!({"archived":true,"request_id":request_id,"confirmation_id":confirmation_id,"jobs_preserved":true})
            }
            AuthCommand::ForwardingHistoryRequest { token, request_id } => {
                let binding = denied(Binding::from_owner(auth, &token))?;
                let receipt = match self.existing(binding)? {
                    Some(q) => denied(q.history_receipt_owner(auth, &token, &request_id))?,
                    None => None,
                };
                json!({"known":receipt.is_some(),"request_id":request_id,"receipt":receipt,"not_found_is_not_proof":true})
            }
            _ => return Err(Error::Forbidden),
        })
    }
}
fn sequence(s: &str) -> Result<i64> {
    s.parse::<i64>()
        .ok()
        .filter(|n| *n >= 0 && n.to_string() == s)
        .ok_or(Error::InvalidInput)
}

#[cfg(test)]
mod tests;
