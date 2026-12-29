// SPDX-License-Identifier: AGPL-3.0-only
//! Confirmed WPA2 provisioning by a recent owner or an approved `network.manage` client
//! (`Auth::network_manager`); a trial stays bound to the exact principal that began it.
//! NM owns the finite rollback timer, not the Core task.
use super::*;
use rustsimhub_wire::AuthCommand;
use serde_json::{json, Value};
use std::time::Instant;
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;
mod receipt;

static ENABLED: OnceLock<bool> = OnceLock::new();
static ACTIVE: tokio::sync::Mutex<Option<Session>> = tokio::sync::Mutex::const_new(None);
const DEADLINE: Duration = Duration::from_secs(40);
pub fn enabled() -> bool {
    ENABLED.get() == Some(&true)
}
pub fn enable(path: &Path) -> Result<()> {
    super::enable(path)?;
    ENABLED.set(true).map_err(|_| Error::Forbidden)
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Starting,
    Connecting,
    Ready,
    Saving,
    Saved,
    RolledBack,
    Unknown,
}
impl State {
    fn terminal(self) -> bool {
        matches!(self, Self::Saved | Self::RolledBack | Self::Unknown)
    }
}
struct Credentials {
    ssid: String,
    passphrase: Zeroizing<String>,
}
impl Credentials {
    fn valid(&self) -> bool {
        rustsimhub_wire::wifi_credentials_valid(&self.ssid, &self.passphrase)
    }
    fn fingerprint(&self, save_when_ready: bool) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update((self.ssid.len() as u64).to_be_bytes());
        h.update(self.ssid.as_bytes());
        h.update(self.passphrase.as_bytes());
        h.update([u8::from(save_when_ready)]);
        h.finalize().into()
    }
}
enum TrialOwner {
    Normal {
        principal: Principal,
        fingerprint: [u8; 32],
    },
    #[cfg(feature = "recovery-execution")]
    Recovery(Arc<crate::recovery_body::CoreRecoveryTrial>),
    #[cfg(feature = "recovery-execution")]
    RecoveryClosed,
}
struct Session {
    id: String,
    key: String,
    owner: TrialOwner,
    state: Arc<tokio::sync::Mutex<State>>,
    control: mpsc::Sender<Control>,
    deadline: Instant,
}
impl Session {
    /// Only the exact principal (key, kind, scopes, generation) that began a trial may see or
    /// steer it; an owner and an approved client never reach each other's trial.
    fn owned_by(&self, id: &str, p: &Principal) -> Result<()> {
        if self.id != id || !matches!(&self.owner,TrialOwner::Normal{principal,..} if principal==p)
        {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
    /// A reused idempotency key replays only for the same principal and the same input.
    fn replays(&self, p: &Principal, fingerprint: &[u8; 32]) -> Result<()> {
        if !matches!(&self.owner,TrialOwner::Normal{principal,fingerprint:original} if principal==p && original==fingerprint)
        {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
}
enum ControlAuthority {
    Normal,
    Shutdown,
    #[cfg(feature = "recovery-execution")]
    Recovery(Arc<rustsimhub_auth::RecoveryTrialControl>),
    #[cfg(feature = "recovery-execution")]
    RecoveryPending(Box<recovery::PendingControl>),
}
struct Control {
    authority: ControlAuthority,
    confirm: bool,
    reply: oneshot::Sender<State>,
}
fn view(id: &str, state: State, deadline: Instant) -> Value {
    json!({"trial_id":id,"state":state,"expires_in_seconds":deadline.saturating_duration_since(Instant::now()).as_secs(),
        "wifi_only":true,"requires_confirmation":!state.terminal(),"credentials_returned":false,"cellular_activation":false})
}
async fn manager(auth: Arc<Mutex<Auth>>, token: String) -> Result<Principal> {
    tokio::task::spawn_blocking(move || {
        // Authorization queries from another client are not a revocation.
        // This runs on the blocking pool; inspect the current grant after the
        // in-flight Auth operation releases its lock.
        let mut a = auth.lock().map_err(|_| Error::Busy)?;
        a.network_manager(&token)
    })
    .await
    .map_err(|_| Error::Busy)?
}
struct ManagerGate {
    auth: Arc<Mutex<Auth>>,
    token: String,
    expected: Principal,
    save_when_ready: bool,
}
impl Gate for ManagerGate {
    async fn check(&self) -> Result<()> {
        if manager(self.auth.clone(), self.token.clone()).await? != self.expected {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
}
struct Audit {
    limit: Duration,
    started: PathBuf,
    confirmation: PathBuf,
    result: PathBuf,
    record: Value,
}
impl Audit {
    fn new(dir: &Path, key: &str, p: &Principal) -> Result<Self> {
        directory(dir)?;
        let digest = Sha256::digest(key.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let prefix = dir.join(format!("wifi-{digest}"));
        Ok(Self {
            limit: DEADLINE,
            started: prefix.with_extension("started"),
            confirmation: prefix.with_extension("confirmation"),
            result: prefix.with_extension("result"),
            record: json!({"schema":1,"principal":p.id,"generation":p.generation}),
        })
    }
    fn write(&self, path: &Path, value: &Value) -> Result<()> {
        rustsimhub_auth::write_private_new(
            path,
            &serde_json::to_vec(value).map_err(|_| Error::InvalidInput)?,
        )
    }
    fn begin(&self) -> Result<()> {
        if std::fs::read_dir(self.started.parent().ok_or(Error::Forbidden)?)
            .map_err(|_| Error::Io)?
            .take(385)
            .count()
            >= 384
        {
            return Err(Error::Busy);
        }
        self.write(&self.started, &self.record)
    }
    fn confirm(&self, id: &str) -> Result<()> {
        // The user's choice becomes durable BEFORE attempting persistence. A crash cannot be
        // advertised as a known failed save, nor may a request silently replay after restart.
        let mut record = self.record.clone();
        record["trial_id"] = id.into();
        self.write(&self.confirmation, &record)
    }
    fn finish(&self, state: State) -> Result<()> {
        let mut record = self.record.clone();
        record["state"] = serde_json::to_value(state).map_err(|_| Error::Io)?;
        self.write(&self.result, &record)
    }
}
trait ProvisionBackend {
    fn start(
        &mut self,
        c: &Credentials,
        id: &str,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
    fn ready(&self) -> impl std::future::Future<Output = Result<bool>> + Send;
    fn commit(&mut self, c: &Credentials) -> impl std::future::Future<Output = Result<()>> + Send;
    fn rollback(&mut self) -> impl std::future::Future<Output = Result<()>> + Send;
}
trait ProvisionGate: Gate {
    fn save_when_ready(&self) -> bool {
        false
    }
    // Admission and consumption share this original actor's sequence. A
    // rejected/unexecuted pending request is not authority for any effect.
    async fn admit_control(
        &self,
        authority: ControlAuthority,
        _: bool,
        _: bool,
    ) -> Result<Option<ControlAuthority>> {
        Ok(Some(authority))
    }
    async fn wait_control_tick(&self) {
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    async fn check_control(&self, authority: &ControlAuthority, confirm: bool) -> Result<()> {
        match authority {
            ControlAuthority::Normal => {
                if confirm {
                    self.check().await
                } else {
                    Ok(())
                }
            }
            ControlAuthority::Shutdown if !confirm => Ok(()),
            _ => Err(Error::Forbidden),
        }
    }
}
impl ProvisionGate for ManagerGate {
    fn save_when_ready(&self) -> bool {
        self.save_when_ready
    }
}
trait TrialAudit: Sync {
    fn limit(&self) -> Duration;
    fn deadline(&self) -> Instant {
        Instant::now() + self.limit()
    }
    async fn progress(&self, _: State) -> Result<()> {
        Ok(())
    }
    async fn confirm_control(&self, id: &str, authority: &ControlAuthority) -> Result<()>;
    async fn finish_trial(&self, state: State, authority: Option<&ControlAuthority>) -> Result<()>;
    async fn retain_unknown(&self) {}
}
impl TrialAudit for Audit {
    fn limit(&self) -> Duration {
        self.limit
    }
    async fn confirm_control(&self, id: &str, _: &ControlAuthority) -> Result<()> {
        self.confirm(id)
    }
    async fn finish_trial(&self, state: State, _: Option<&ControlAuthority>) -> Result<()> {
        self.finish(state)
    }
}
async fn save_ready_trial(
    b: &mut impl ProvisionBackend,
    g: &impl ProvisionGate,
    c: &Credentials,
    id: &str,
    a: &impl TrialAudit,
    state: &tokio::sync::Mutex<State>,
    authority: &ControlAuthority,
) -> Result<bool> {
    g.check_control(authority, true).await?;
    a.confirm_control(id, authority).await?;
    *state.lock().await = State::Saving;
    b.commit(c).await?;
    g.check_control(authority, true).await?;
    Ok(true)
}
async fn run_trial(
    b: &mut impl ProvisionBackend,
    g: &impl ProvisionGate,
    c: Credentials,
    id: &str,
    a: &impl TrialAudit,
    state: &tokio::sync::Mutex<State>,
    rx: &mut mpsc::Receiver<Control>,
) {
    let mut terminal = State::Unknown;
    let mut pending_reply = None;
    let mut pending_authority = None;
    let outcome = tokio::time::timeout_at(tokio::time::Instant::from_std(a.deadline()), async {
        g.check().await?;
        a.progress(State::Starting).await?;
        b.start(&c, id).await?;
        a.progress(State::Connecting).await?;
        *state.lock().await = State::Connecting;
        loop {
            g.check().await?;
            let ready = b.ready().await?;
            a.progress(if ready { State::Ready } else { State::Connecting }).await?;
            *state.lock().await = if ready {
                State::Ready
            } else {
                State::Connecting
            };
            if ready && g.save_when_ready() {
                pending_authority = Some(ControlAuthority::Normal);
                return save_ready_trial(b, g, &c, id, a, state, &ControlAuthority::Normal).await;
            }
            tokio::select! {
                message=rx.recv()=>{
                    let Some(control)=message else { return Ok(false); };
                    let Some(authority)=g.admit_control(control.authority,control.confirm,ready).await? else { continue; };
                    pending_reply=Some(control.reply);
                    pending_authority=Some(authority);
                    let authority=pending_authority.as_ref().ok_or(Error::Forbidden)?;
                    if !control.confirm { g.check_control(authority,false).await?; return Ok(false); }
                    if !ready { return Err(Error::Forbidden); }
                    return save_ready_trial(b, g, &c, id, a, state, authority).await;
                }
                _=g.wait_control_tick()=>{}
            }
        }
    })
    .await;
    match outcome {
        Ok(Ok(true)) => terminal = State::Saved,
        _ => {
            if timeout(Duration::from_secs(5), b.rollback())
                .await
                .is_ok_and(|r| r.is_ok())
            {
                terminal = State::RolledBack;
            }
        }
    }
    if a.finish_trial(terminal, pending_authority.as_ref())
        .await
        .is_err()
    {
        terminal = State::Unknown;
        a.retain_unknown().await;
    }
    *state.lock().await = terminal;
    if let Some(reply) = pending_reply {
        let _ = reply.send(terminal);
    }
}
pub async fn authorized(auth: Arc<Mutex<Auth>>, command: AuthCommand) -> Result<Value> {
    if !enabled() {
        return Err(Error::Forbidden);
    }
    let hidden = matches!(&command, AuthCommand::WifiBeginHidden { .. });
    let save_when_ready = matches!(
        &command,
        AuthCommand::WifiBegin {
            save_when_ready: true,
            ..
        }
    );
    match command {
        AuthCommand::WifiBegin {
            token,
            idempotency_key,
            ssid,
            passphrase,
            ..
        }
        | AuthCommand::WifiBeginHidden {
            token,
            idempotency_key,
            ssid,
            passphrase,
        } => {
            let credentials = Credentials {
                ssid,
                passphrase: Zeroizing::new(passphrase),
            };
            if !credentials.valid()
                || idempotency_key.is_empty()
                || idempotency_key.len() > 128
                || idempotency_key.chars().any(char::is_control)
            {
                return Err(Error::InvalidInput);
            }
            let (p, binding) = receipt::authority(auth.clone(), token.clone()).await?;
            let fingerprint = if hidden {
                let mut h = Sha256::new();
                h.update(b"RustSimHub.USB.HiddenWifi.v1\0");
                h.update(credentials.fingerprint(false));
                h.finalize().into()
            } else {
                credentials.fingerprint(save_when_ready)
            };
            let mut active = ACTIVE.try_lock().map_err(|_| Error::Busy)?;
            if let Some(old) = active.as_ref() {
                let old_state = *old.state.lock().await;
                if old.key == idempotency_key {
                    old.replays(&p, &fingerprint)?;
                    return Ok(view(&old.id, old_state, old.deadline));
                }
                if !old_state.terminal() {
                    return Err(Error::Busy);
                }
            }
            let permit = TRIALS.try_acquire().map_err(|_| Error::Busy)?;
            let network = crate::coordination::global()
                .network()
                .map_err(|_| Error::Busy)?;
            let mut audit = Audit::new(
                DIRECTORY.get().ok_or(Error::Forbidden)?,
                &idempotency_key,
                &p,
            )?;
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes).map_err(|_| Error::Entropy)?;
            let id = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
            audit.record = json!({"schema":2,"principal":p.id,"generation":p.generation,"binding":binding,"trial_id":id});
            audit.begin()?;
            let state = Arc::new(tokio::sync::Mutex::new(State::Starting));
            let (tx, mut rx) = mpsc::channel(1);
            let deadline = Instant::now() + DEADLINE;
            let session = Session {
                id: id.clone(),
                key: idempotency_key,
                owner: TrialOwner::Normal {
                    principal: p.clone(),
                    fingerprint,
                },
                state: state.clone(),
                control: tx,
                deadline,
            };
            *active = Some(session);
            tokio::spawn(async move {
                let gate = ManagerGate {
                    auth,
                    token,
                    expected: p,
                    save_when_ready,
                };
                let mut backend = NmProvision {
                    hidden,
                    ..Default::default()
                };
                run_trial(
                    &mut backend,
                    &gate,
                    credentials,
                    &id,
                    &audit,
                    &state,
                    &mut rx,
                )
                .await;
                drop(permit);
                drop(network);
            });
            Ok(view(
                &active.as_ref().ok_or(Error::Io)?.id,
                State::Starting,
                deadline,
            ))
        }
        AuthCommand::WifiRequest {
            token,
            idempotency_key,
        } => {
            let (p, binding) = receipt::authority(auth.clone(), token.clone()).await?;
            let dir = DIRECTORY.get().ok_or(Error::Forbidden)?.clone();
            let expected = binding.clone();
            let value = tokio::task::spawn_blocking(move || {
                receipt::read(&dir, &idempotency_key, &p, &binding)
            })
            .await
            .map_err(|_| Error::Io)??;
            if receipt::authority(auth, token).await?.1 != expected {
                return Err(Error::Forbidden);
            }
            Ok(value)
        }
        AuthCommand::WifiStatus { token, trial_id } => {
            let p = manager(auth, token).await?;
            let active = ACTIVE.try_lock().map_err(|_| Error::Busy)?;
            let s = active.as_ref().ok_or(Error::Forbidden)?;
            s.owned_by(&trial_id, &p)?;
            let state = *s.state.lock().await;
            Ok(view(&s.id, state, s.deadline))
        }
        AuthCommand::WifiConnectStatus {
            token,
            idempotency_key,
        } => {
            let p = manager(auth, token).await?;
            let active = ACTIVE.try_lock().map_err(|_| Error::Busy)?;
            let s = active
                .as_ref()
                .filter(|s| s.key == idempotency_key)
                .ok_or(Error::Forbidden)?;
            s.owned_by(&s.id, &p)?;
            let state = *s.state.lock().await;
            Ok(view(&s.id, state, s.deadline))
        }
        AuthCommand::WifiConfirm { token, trial_id } => control(auth, token, trial_id, true).await,
        AuthCommand::WifiCancel { token, trial_id } => control(auth, token, trial_id, false).await,
        _ => Err(Error::Forbidden),
    }
}
async fn control(
    auth: Arc<Mutex<Auth>>,
    token: String,
    id: String,
    confirm: bool,
) -> Result<Value> {
    let p = manager(auth, token).await?;
    let (tx, deadline) = {
        let active = ACTIVE.try_lock().map_err(|_| Error::Busy)?;
        let s = active.as_ref().ok_or(Error::Forbidden)?;
        s.owned_by(&id, &p)?;
        let state = *s.state.lock().await;
        if state.terminal() {
            return Ok(view(&id, state, s.deadline));
        }
        if confirm && (state != State::Ready || Instant::now() >= s.deadline) {
            return Err(Error::Forbidden);
        }
        (s.control.clone(), s.deadline)
    };
    let (reply, rx) = oneshot::channel();
    tx.try_send(Control {
        authority: ControlAuthority::Normal,
        confirm,
        reply,
    })
    .map_err(|_| Error::Busy)?;
    let state = timeout(Duration::from_secs(8), rx)
        .await
        .map_err(|_| Error::Busy)?
        .map_err(|_| Error::Busy)?;
    Ok(view(&id, state, deadline))
}
pub async fn shutdown() {
    if !enabled() {
        return;
    }
    stop_active().await;
}
async fn stop_active() {
    let tx = {
        let active = ACTIVE.lock().await;
        active.as_ref().map(|s| s.control.clone())
    };
    if let Some(tx) = tx {
        let (reply, rx) = oneshot::channel();
        let _ = tx.try_send(Control {
            authority: ControlAuthority::Shutdown,
            confirm: false,
            reply,
        });
        let _ = timeout(Duration::from_secs(6), rx).await;
    }
}

type Settings = HashMap<String, HashMap<String, OwnedValue>>;
fn string(value: &str) -> OwnedValue {
    OwnedValue::from(zbus::zvariant::Str::from(value))
}
fn uuid(id: &str) -> String {
    format!(
        "{}-{}-4{}-8{}-{}",
        &id[..8],
        &id[8..12],
        &id[12..15],
        &id[15..18],
        &id[18..30]
    )
}
#[cfg(test)]
fn settings(c: &Credentials, id: &str, confirmed: bool) -> Result<Settings> {
    settings_mode(c, id, confirmed, false)
}
#[cfg(test)]
pub(super) fn saved_wifi_fixture(ssid: &str, password: &str, id: &str) -> Settings {
    let credentials = Credentials {
        ssid: ssid.into(),
        passphrase: Zeroizing::new(password.into()),
    };
    settings(&credentials, id, true).unwrap()
}
fn settings_mode(c: &Credentials, id: &str, confirmed: bool, hidden: bool) -> Result<Settings> {
    Ok(HashMap::from([
        (
            "connection".into(),
            HashMap::from([
                ("id".into(), string("RustSimHub Wi-Fi")),
                ("uuid".into(), string(&uuid(id))),
                ("type".into(), string("802-11-wireless")),
                ("interface-name".into(), string("wlan0")),
                ("autoconnect".into(), OwnedValue::from(confirmed)),
                ("autoconnect-priority".into(), OwnedValue::from(50i32)),
                ("autoconnect-retries".into(), OwnedValue::from(0i32)),
            ]),
        ),
        (
            "802-11-wireless".into(),
            HashMap::from([
                (
                    "ssid".into(),
                    OwnedValue::try_from(zbus::zvariant::Value::from(c.ssid.as_bytes().to_vec()))
                        .map_err(|_| Error::InvalidInput)?,
                ),
                ("mode".into(), string("infrastructure")),
                ("hidden".into(), OwnedValue::from(hidden)),
            ]),
        ),
        (
            "802-11-wireless-security".into(),
            HashMap::from([
                ("key-mgmt".into(), string("wpa-psk")),
                (
                    "proto".into(),
                    OwnedValue::try_from(zbus::zvariant::Value::from(vec!["rsn"]))
                        .map_err(|_| Error::InvalidInput)?,
                ),
                ("psk".into(), string(&c.passphrase)),
                ("psk-flags".into(), OwnedValue::from(0u32)),
            ]),
        ),
        (
            "ipv4".into(),
            HashMap::from([
                ("method".into(), string("auto")),
                ("may-fail".into(), OwnedValue::from(false)),
            ]),
        ),
        (
            "ipv6".into(),
            HashMap::from([
                ("method".into(), string("disabled")),
                ("never-default".into(), OwnedValue::from(true)),
            ]),
        ),
    ]))
}
#[derive(Default)]
struct NmProvision {
    hidden: bool,
    #[cfg(feature = "recovery-execution")]
    recovery: Option<Arc<crate::recovery_body::CoreRecoveryTrial>>,
    #[cfg(feature = "recovery-execution")]
    recovery_auth: Option<Arc<Mutex<Auth>>>,
    nm: Option<NetworkManager>,
    base: Option<Snapshot>,
    cp: Option<OwnedObjectPath>,
    profile: Option<OwnedObjectPath>,
    id: String,
    ssid: Vec<u8>,
    activation_uncertain: bool,
}
impl NmProvision {
    async fn check_recovery(&self) -> Result<()> {
        #[cfg(feature = "recovery-execution")]
        match (&self.recovery, &self.recovery_auth) {
            (Some(trial), Some(auth)) => {
                recovery::check_native_trial(auth.clone(), trial.clone()).await?
            }
            (None, None) => {}
            _ => return Err(Error::Forbidden),
        }
        Ok(())
    }
    fn parts(&self) -> Result<(&NetworkManager, &Snapshot)> {
        Ok((
            self.nm.as_ref().ok_or(Error::Io)?,
            self.base.as_ref().ok_or(Error::Io)?,
        ))
    }
    async fn exact_profile(&self) -> Result<()> {
        let (nm, b) = self.parts()?;
        nm.owner_fence(b).await?;
        let proxy = nm
            .proxy(
                &b.owner,
                self.profile.as_ref().ok_or(Error::Io)?.as_str(),
                "org.freedesktop.NetworkManager.Settings.Connection",
            )
            .await?;
        let s: Settings = proxy
            .call("GetSettings", &())
            .await
            .map_err(|_| Error::Io)?;
        let connection = s.get("connection").ok_or(Error::Forbidden)?;
        let ssid: Vec<u8> = s
            .get("802-11-wireless")
            .and_then(|w| w.get("ssid"))
            .ok_or(Error::Forbidden)?
            .try_clone()
            .map_err(|_| Error::Io)?
            .try_into()
            .map_err(|_| Error::Forbidden)?;
        if connection
            .get("uuid")
            .and_then(|v| <&str>::try_from(v).ok())
            != Some(uuid(&self.id).as_str())
            || connection
                .get("type")
                .and_then(|v| <&str>::try_from(v).ok())
                != Some("802-11-wireless")
            || connection
                .get("interface-name")
                .and_then(|v| <&str>::try_from(v).ok())
                != Some("wlan0")
            || ssid != self.ssid
            || s.get("802-11-wireless")
                .and_then(|w| match w.get("hidden") {
                    Some(v) => bool::try_from(v).ok(),
                    None => Some(false), // NetworkManager's default; it may omit false.
                })
                != Some(self.hidden)
        {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
    async fn checkpoint_present(&self) -> Result<bool> {
        let (nm, b) = self.parts()?;
        nm.owner_fence(b).await?;
        let proxy = nm.proxy(&b.owner, ROOT, NM).await?;
        let paths: Vec<OwnedObjectPath> = proxy
            .get_property("Checkpoints")
            .await
            .map_err(|_| Error::Io)?;
        Ok(self.cp.as_ref().is_some_and(|cp| paths.contains(cp)))
    }
}
impl ProvisionBackend for NmProvision {
    async fn start(&mut self, c: &Credentials, id: &str) -> Result<()> {
        self.nm = Some(NetworkManager {
            c: zbus::Connection::system().await.map_err(|_| Error::Io)?,
        });
        self.id = id.into();
        self.ssid = c.ssid.as_bytes().to_vec();
        let nm = self.nm.as_ref().ok_or(Error::Io)?;
        #[cfg(feature = "recovery-execution")]
        let base = if let Some(trial) = &self.recovery {
            nm.snapshot_recovery(trial).await?
        } else {
            nm.snapshot_inner(true).await?
        };
        #[cfg(not(feature = "recovery-execution"))]
        let base = nm.snapshot_inner(true).await?;
        self.base = Some(base);
        let b = self.base.as_ref().ok_or(Error::Io)?;
        nm.cellular_autoconnect_absent(&b.owner).await?;
        nm.fence(b).await?;
        self.check_recovery().await?;
        let proxy = nm.proxy(&b.owner, ROOT, NM).await?;
        let cp: OwnedObjectPath = proxy
            .call("CheckpointCreate", &(vec![b.wifi.clone()], 45u32, 0u32))
            .await
            .map_err(|_| Error::Io)?;
        if !cp
            .as_str()
            .starts_with("/org/freedesktop/NetworkManager/Checkpoint/")
        {
            return Err(Error::Forbidden);
        }
        self.cp = Some(cp);
        nm.fence(b).await?;
        if b.profile.as_str() != "/" && nm.active_profile(&b.owner, &b.wifi).await? != b.profile {
            return Err(Error::Forbidden);
        }
        let options = HashMap::from([
            ("persist", string("volatile")),
            ("bind-activation", string("dbus-client")),
        ]);
        self.check_recovery().await?;
        self.activation_uncertain = true;
        let (profile, active, _): (
            OwnedObjectPath,
            OwnedObjectPath,
            HashMap<String, OwnedValue>,
        ) = proxy
            .call(
                "AddAndActivateConnection2",
                &(
                    settings_mode(c, id, false, self.hidden)?,
                    &b.wifi,
                    OwnedObjectPath::try_from("/").map_err(|_| Error::Io)?,
                    options,
                ),
            )
            .await
            .map_err(|_| Error::Io)?;
        if !profile
            .as_str()
            .starts_with("/org/freedesktop/NetworkManager/Settings/")
            || !active
                .as_str()
                .starts_with("/org/freedesktop/NetworkManager/ActiveConnection/")
        {
            return Err(Error::Forbidden);
        }
        self.profile = Some(profile);
        self.activation_uncertain = false;
        nm.fence(b).await?;
        self.exact_profile().await
    }
    async fn ready(&self) -> Result<bool> {
        let (nm, b) = self.parts()?;
        nm.fence(b).await?;
        nm.cellular_autoconnect_absent(&b.owner).await?;
        if !self.checkpoint_present().await? {
            return Err(Error::Forbidden);
        }
        self.exact_profile().await?;
        if nm.active_profile(&b.owner, &b.wifi).await.ok().as_ref() != self.profile.as_ref() {
            return Ok(false);
        }
        let device = nm
            .proxy(
                &b.owner,
                b.wifi.as_str(),
                "org.freedesktop.NetworkManager.Device",
            )
            .await?;
        let wireless = nm
            .proxy(
                &b.owner,
                b.wifi.as_str(),
                "org.freedesktop.NetworkManager.Device.Wireless",
            )
            .await?;
        let access: OwnedObjectPath = wireless
            .get_property("ActiveAccessPoint")
            .await
            .map_err(|_| Error::Io)?;
        if !access
            .as_str()
            .starts_with("/org/freedesktop/NetworkManager/AccessPoint/")
        {
            return Ok(false);
        }
        let ap = nm
            .proxy(
                &b.owner,
                access.as_str(),
                "org.freedesktop.NetworkManager.AccessPoint",
            )
            .await?;
        let actual_ssid: Vec<u8> = ap.get_property("Ssid").await.map_err(|_| Error::Io)?;
        if actual_ssid != self.ssid {
            return Err(Error::Forbidden);
        }
        let ip: OwnedObjectPath = device
            .get_property("Ip4Config")
            .await
            .map_err(|_| Error::Io)?;
        if !ip
            .as_str()
            .starts_with("/org/freedesktop/NetworkManager/IP4Config/")
        {
            return Ok(false);
        }
        let proxy = nm
            .proxy(
                &b.owner,
                ip.as_str(),
                "org.freedesktop.NetworkManager.IP4Config",
            )
            .await?;
        let rows: Vec<HashMap<String, OwnedValue>> = proxy
            .get_property("AddressData")
            .await
            .map_err(|_| Error::Io)?;
        if rows.len() > 16 {
            return Err(Error::Forbidden);
        }
        Ok(rows.iter().any(|r| {
            r.get("address")
                .and_then(|v| <&str>::try_from(v).ok())
                .and_then(|s| s.parse::<std::net::Ipv4Addr>().ok())
                .is_some_and(|ip| {
                    !ip.is_unspecified()
                        && !ip.is_loopback()
                        && !ip.is_link_local()
                        && !ip.is_multicast()
                })
        }))
    }
    async fn commit(&mut self, c: &Credentials) -> Result<()> {
        if !self.ready().await? {
            return Err(Error::Forbidden);
        }
        let (nm, b) = self.parts()?;
        let proxy = nm
            .proxy(
                &b.owner,
                self.profile.as_ref().ok_or(Error::Io)?.as_str(),
                "org.freedesktop.NetworkManager.Settings.Connection",
            )
            .await?;
        self.check_recovery().await?;
        let _: HashMap<String, OwnedValue> = proxy
            .call(
                "Update2",
                &(
                    settings_mode(c, &self.id, true, self.hidden)?,
                    1u32,
                    HashMap::<String, OwnedValue>::new(),
                ),
            )
            .await
            .map_err(|_| Error::Io)?;
        // A late save reply cannot authorize discarding our rollback handle.
        // Compensation deliberately does NOT require a still-live grant.
        self.check_recovery().await?;
        self.exact_profile().await?;
        if proxy
            .get_property::<bool>("Unsaved")
            .await
            .map_err(|_| Error::Io)?
            || proxy
                .get_property::<u32>("Flags")
                .await
                .map_err(|_| Error::Io)?
                & 4
                != 0
        {
            return Err(Error::Forbidden);
        }
        if !self.ready().await? {
            return Err(Error::Forbidden);
        }
        self.check_recovery().await?;
        let root = nm.proxy(&b.owner, ROOT, NM).await?;
        root.call::<_, _, ()>("CheckpointDestroy", &(self.cp.as_ref().ok_or(Error::Io)?,))
            .await
            .map_err(|_| Error::Io)?;
        nm.fence(b).await?;
        if self.checkpoint_present().await? {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
    async fn rollback(&mut self) -> Result<()> {
        if self.base.is_none() {
            return Ok(());
        }
        let (nm, b) = self.parts()?;
        nm.owner_fence(b).await?;
        if self.checkpoint_present().await? {
            nm.restore(b, self.cp.as_ref().ok_or(Error::Io)?).await?;
        }
        if let Some(profile) = &self.profile {
            let root = nm
                .proxy(
                    &b.owner,
                    "/org/freedesktop/NetworkManager/Settings",
                    "org.freedesktop.NetworkManager.Settings",
                )
                .await?;
            let profiles: Vec<OwnedObjectPath> = root
                .call("ListConnections", &())
                .await
                .map_err(|_| Error::Io)?;
            if profiles.len() > 64 {
                return Err(Error::Forbidden);
            }
            if profiles.contains(profile) {
                self.exact_profile().await?;
                nm.proxy(
                    &b.owner,
                    profile.as_str(),
                    "org.freedesktop.NetworkManager.Settings.Connection",
                )
                .await?
                .call::<_, _, ()>("Delete", &())
                .await
                .map_err(|_| Error::Io)?;
            }
        }
        if b.profile.as_str() != "/"
            && nm.active_profile(&b.owner, &b.wifi).await.ok().as_ref() != Some(&b.profile)
        {
            let proxy = nm.proxy(&b.owner, ROOT, NM).await?;
            let _: OwnedObjectPath = proxy
                .call(
                    "ActivateConnection",
                    &(
                        &b.profile,
                        &b.wifi,
                        OwnedObjectPath::try_from("/").map_err(|_| Error::Io)?,
                    ),
                )
                .await
                .map_err(|_| Error::Io)?;
        }
        let restored: Result<()> = timeout(Duration::from_secs(3), async {
            loop {
                nm.owner_fence(b).await?;
                let disconnected = if b.profile.as_str() == "/" {
                    nm.proxy(
                        &b.owner,
                        b.wifi.as_str(),
                        "org.freedesktop.NetworkManager.Device",
                    )
                    .await?
                    .get_property::<u32>("State")
                    .await
                    .map_err(|_| Error::Io)?
                        == 30
                } else {
                    false
                };
                if disconnected
                    || nm.active_profile(&b.owner, &b.wifi).await.ok().as_ref() == Some(&b.profile)
                {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .map_err(|_| Error::Busy)?;
        restored?;
        // A successful Delete/CheckpointDestroy reply and a disconnected
        // radio do not prove that a temporary or partly persisted candidate
        // is gone. Never turn residual state into rollback_verified=true.
        if self.activation_uncertain || self.checkpoint_present().await? {
            Err(Error::Forbidden)
        } else {
            if let Some(profile) = &self.profile {
                let profiles: Vec<OwnedObjectPath> = nm
                    .proxy(
                        &b.owner,
                        "/org/freedesktop/NetworkManager/Settings",
                        "org.freedesktop.NetworkManager.Settings",
                    )
                    .await?
                    .call("ListConnections", &())
                    .await
                    .map_err(|_| Error::Io)?;
                if profiles.len() > 64 || profiles.contains(profile) {
                    return Err(Error::Forbidden);
                }
                nm.owner_fence(b).await?;
            }
            Ok(())
        }
    }
}
#[cfg(test)]
mod tests;

#[cfg(feature = "recovery-execution")]
mod recovery;
#[cfg(feature = "recovery-execution")]
pub use recovery::{recovery, recovery_v1, RecoveryErrorV1, RecoveryReply, RecoveryResponseV1};
