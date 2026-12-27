//! Local desk phones share the cellular call arbiter, never an owner bearer.
use super::*;
use rustsimhub_airsim::Backend;
use rustsimhub_wire::{SipAccountChange, SipLine};
use std::time::Instant;
use zeroize::Zeroize;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    // Independent from the private SIP agent generation and all credentials.
    revision: String,
    lines: Vec<SipLine>,
}

impl Policy {
    fn provision(count: u8, old: Option<&Policy>) -> Result<Self, Error> {
        let lines = (0..usize::from(count))
            .map(|i| {
                old.and_then(|p| p.lines.get(i))
                    .cloned()
                    .unwrap_or_else(|| SipLine {
                        extension: 201 + i as u16,
                        label: String::new(),
                        ring: true,
                        outbound: true,
                    })
            })
            .collect();
        Ok(Self {
            revision: hex(&random::<16>()?),
            lines,
        })
    }

    fn mask(&self, enabled: impl Fn(&SipLine) -> bool) -> u8 {
        self.lines
            .iter()
            .enumerate()
            .fold(0, |bits, (i, line)| bits | (u8::from(enabled(line)) << i))
    }
}

fn policy_field<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Policy>, D::Error> {
    // A missing field is the pre-policy format. An explicit null is invalid.
    Policy::deserialize(d).map(Some)
}

// Keep the 1.235 reader bootable without silently expanding phone access on
// automatic rollback. Only an unrestricted line may authenticate without policy.
// The extra field is private credential material, never part of SipStatus.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredConfig {
    seed: [u8; 32],
    generation: String,
    passwords: Vec<String>,
    #[serde(default, deserialize_with = "policy_field")]
    policy: Option<Policy>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    restricted_passwords: Vec<(u16, String)>,
}

struct Config {
    seed: [u8; 32],
    generation: String,
    passwords: Vec<String>,
    policy: Policy,
}

impl Drop for StoredConfig {
    fn drop(&mut self) {
        self.seed.zeroize();
        self.passwords.zeroize();
        for (_, value) in &mut self.restricted_passwords {
            value.zeroize();
        }
    }
}

impl Drop for Config {
    fn drop(&mut self) {
        self.seed.zeroize();
        self.passwords.zeroize();
    }
}

impl StoredConfig {
    fn read(mut self) -> Result<Config, Error> {
        let count = self.passwords.len();
        if !(1..=3).contains(&count)
            || self.generation.len() != 32
            || self.passwords.iter().any(|p| p.len() != 24)
        {
            return Err(Error::Storage);
        }
        let policy = match self.policy.take() {
            Some(p) if SipLine::valid_set(&p.lines, &p.revision) && p.lines.len() == count => p,
            Some(_) => return Err(Error::Storage),
            // A genuine legacy file has no policy or restricted credentials.
            // Upgrading never rewrites it or invalidates an existing phone.
            None => Policy::provision(count as u8, None)?,
        };
        let mut restricted = self.restricted_passwords.iter_mut();
        for (line, legacy) in policy.lines.iter().zip(&mut self.passwords) {
            if !line.ring || !line.outbound {
                let (extension, pass) = restricted.next().ok_or(Error::Storage)?;
                if *extension != line.extension || pass.len() != 24 || pass == legacy {
                    return Err(Error::Storage);
                }
                std::mem::swap(pass, legacy);
            }
        }
        if restricted.next().is_some() {
            return Err(Error::Storage);
        }
        Ok(Config {
            seed: self.seed,
            generation: std::mem::take(&mut self.generation),
            passwords: std::mem::take(&mut self.passwords),
            policy,
        })
    }

    fn encode(current: Option<&Config>) -> Result<Zeroizing<Vec<u8>>, Error> {
        let Some(config) = current else {
            return Ok(Zeroizing::new(b"null".to_vec()));
        };
        let mut disk = Self {
            seed: config.seed,
            generation: config.generation.clone(),
            passwords: config.passwords.clone(),
            policy: Some(config.policy.clone()),
            restricted_passwords: vec![],
        };
        for (line, password) in config.policy.lines.iter().zip(&mut disk.passwords) {
            if !line.ring || !line.outbound {
                // Never give a 1.235 registrar the working credential of a
                // restricted extension. No fallback password is ever issued.
                let inactive = hex(&random::<12>()?);
                if config.passwords.contains(&inactive) {
                    return Err(Error::Storage);
                }
                disk.restricted_passwords
                    .push((line.extension, std::mem::replace(password, inactive)));
            }
        }
        serde_json::to_vec(&disk)
            .map(Zeroizing::new)
            .map_err(|_| Error::Storage)
    }
}
enum PasswordEdit {
    Legacy,
    NewOnly,
    One(u16),
    All,
}
#[derive(Default)]
struct Runtime {
    config: Option<Config>,
    session: Option<Zeroizing<String>>,
    book: CallBook,
    report: Option<(Instant, String, u8)>,
}
#[derive(Clone)]
pub(crate) struct Phones {
    path: PathBuf,
    calls: Arc<dyn CallPort>,
    state: Arc<Mutex<Runtime>>,
}
impl Phones {
    pub(crate) fn open(dir: &Path, calls: Arc<dyn CallPort>) -> Result<Self, Error> {
        let path = dir.join("sip.json");
        let config = if path.try_exists().map_err(|_| Error::Io)? {
            let b = Zeroizing::new(
                rustsimhub_auth::read_private(&path, 4096).map_err(|_| Error::Storage)?,
            );
            serde_json::from_slice::<Option<StoredConfig>>(&b)
                .map_err(|_| Error::Storage)?
                .map(StoredConfig::read)
                .transpose()?
        } else {
            None
        };
        Ok(Self {
            path,
            calls,
            state: Arc::new(Mutex::new(Runtime {
                config,
                ..Default::default()
            })),
        })
    }
    fn require_idle(&self, token: &str) -> Result<(), Error> {
        // Do not hold Auth while calling the call controller. Its catalogue
        // includes incoming calls that have not yet acquired a lease.
        let status = self
            .calls
            .request(
                &tokio::runtime::Handle::current(),
                AuthCommand::CallStatus {
                    token: token.to_owned(),
                },
            )
            .map_err(|_| Error::Busy)?;
        if status["available"] != true
            || !status["live_calls"].as_array().is_some_and(Vec::is_empty)
        {
            return Err(Error::Busy);
        }
        Ok(())
    }

    fn provision(
        &self,
        auth: &Arc<Mutex<Auth>>,
        state: &mut Runtime,
        token: &str,
        count: u8,
        edit: PasswordEdit,
    ) -> Result<Value, Error> {
        if count > 3 {
            return Err(Error::InvalidInput);
        }
        auth.try_lock()
            .map_err(|_| Error::Busy)?
            .recent_owner(token)?;
        if state.book.lease.is_some() {
            return Err(Error::Busy);
        }
        let previous = state.config.as_ref();
        if previous.is_some() {
            self.require_idle(token)?;
        }
        let mut a = auth.try_lock().map_err(|_| Error::Busy)?;
        a.recent_owner(token)?;
        let mut issued = Vec::new();
        let next = if count == 0 {
            None
        } else {
            let mut passwords = Vec::with_capacity(count.into());
            for i in 0..usize::from(count) {
                let extension = 201 + i as u16;
                let keep = match edit {
                    PasswordEdit::NewOnly => true,
                    PasswordEdit::One(id) => id != extension,
                    PasswordEdit::All | PasswordEdit::Legacy => false,
                };
                if let Some(old) = previous.and_then(|c| c.passwords.get(i)).filter(|_| keep) {
                    passwords.push(old.clone());
                } else {
                    let password = hex(&random::<12>()?);
                    if !matches!(edit, PasswordEdit::Legacy) {
                        issued.push(json!({"extension":extension,"password":password}));
                    }
                    passwords.push(password);
                }
            }
            Some(Config {
                seed: if let Some(old) = previous {
                    old.seed
                } else {
                    random()?
                },
                generation: hex(&random::<16>()?),
                passwords,
                policy: Policy::provision(count, previous.map(|c| &c.policy))?,
            })
        };
        let bytes = StoredConfig::encode(next.as_ref())?;
        let mut granted = None;
        if let Some(c) = &next {
            let key = Auth::gateway_public_key(&c.seed);
            if a.current_principal(key).is_err() {
                // Changing a password must not undo an explicit revocation.
                if previous.is_some() {
                    return Err(Error::Forbidden);
                }
                a.approve_gateway_client(
                    token,
                    &c.seed,
                    &[
                        Scope::StatusRead,
                        Scope::CallsRead,
                        Scope::CallsControl,
                        Scope::MediaUse,
                    ],
                )?;
                granted = Some(key);
            }
        } else if let Some(c) = previous {
            let key = Auth::gateway_public_key(&c.seed);
            if a.current_principal(key).is_ok() {
                a.revoke(token, key)?;
            }
        }
        let revision = next.as_ref().map(|c| &c.policy).map(|p| &p.revision);
        let reply = if matches!(edit, PasswordEdit::Legacy) {
            json!({"count":count,"passwords":next.as_ref().map(|c|&c.passwords),"revision":revision})
        } else {
            json!({"outcome":"saved","count":count,"issued":issued,"revision":revision})
        };
        let mut installed = false;
        let result = replace_private(&self.path, &bytes, || {
            installed = true;
            *state = Runtime {
                config: next,
                ..Default::default()
            }
        });
        if !installed {
            if let Some(key) = granted {
                a.revoke(token, key)?;
            }
        }
        result?;
        Ok(reply)
    }
    pub(crate) fn run(
        &self,
        auth: &Arc<Mutex<Auth>>,
        command: AuthCommand,
    ) -> Result<Value, Error> {
        let mut guard = self.state.lock().map_err(|_| Error::Busy)?;
        let state = &mut *guard;
        match command {
            AuthCommand::SipStatus { token } => {
                auth.try_lock()
                    .map_err(|_| Error::Busy)?
                    .owner_session(&token)?;
                let count = state.config.as_ref().map_or(0, |c| c.passwords.len());
                let report = state
                    .report
                    .as_ref()
                    .filter(|r| r.0.elapsed() < Duration::from_secs(8));
                Ok(
                    json!({"account_edits":true,"count":count,"address":report.map(|r|&r.1),"registered":report.map_or(0,|r|r.2),
                        "policy":state.config.as_ref().map(|c| &c.policy)}),
                )
            }
            AuthCommand::SipSetLines {
                token,
                revision,
                lines,
            } => {
                if !SipLine::valid_set(&lines, &revision) {
                    return Err(Error::InvalidInput);
                }
                auth.try_lock()
                    .map_err(|_| Error::Busy)?
                    .recent_owner(&token)?;
                let config = state.config.as_mut().ok_or(Error::Forbidden)?;
                let current = &config.policy;
                if current.revision != revision {
                    return Ok(json!({"outcome":"stale"}));
                }
                if lines.len() != config.passwords.len() {
                    return Err(Error::InvalidInput);
                }
                if current.lines == lines {
                    return Ok(json!({"outcome":"unchanged"}));
                }
                if state.book.lease.is_some() {
                    return Err(Error::Busy);
                }
                self.require_idle(&token)?;
                let mut owner = auth.try_lock().map_err(|_| Error::Busy)?;
                owner.recent_owner(&token)?;
                let old = std::mem::replace(
                    &mut config.policy,
                    Policy {
                        revision: hex(&random::<16>()?),
                        lines,
                    },
                );
                let mut installed = false;
                let mut persist = || {
                    let bytes = StoredConfig::encode(Some(config))?;
                    replace_private(&self.path, &bytes, || installed = true)
                };
                if let Err(e) = persist() {
                    if !installed {
                        config.policy = old;
                    }
                    return Err(e);
                }
                Ok(json!({"outcome":"saved"}))
            }
            AuthCommand::SipConfigure { token, count } => {
                self.provision(auth, state, &token, count, PasswordEdit::Legacy)
            }
            AuthCommand::SipEditAccounts {
                token,
                revision,
                change,
            } => {
                if !change.valid(&revision) {
                    return Err(Error::InvalidInput);
                }
                auth.try_lock()
                    .map_err(|_| Error::Busy)?
                    .recent_owner(&token)?;
                let config = state.config.as_ref();
                let seen = match config {
                    Some(c) => c.policy.revision.as_str(),
                    None => "",
                };
                if revision != seen {
                    return Ok(json!({"outcome":"stale"}));
                }
                let n = config.map_or(0, |c| c.passwords.len() as u8);
                let (count, edit) = match change {
                    SipAccountChange::SetCount { count } if count == n => {
                        return Ok(json!({"outcome":"unchanged"}))
                    }
                    SipAccountChange::SetCount { count } => (count, PasswordEdit::NewOnly),
                    SipAccountChange::ResetPassword { extension }
                        if extension <= 200 + u16::from(n) =>
                    {
                        (n, PasswordEdit::One(extension))
                    }
                    SipAccountChange::ResetPassword { .. } => return Err(Error::InvalidInput),
                    SipAccountChange::ResetAll {} => (n, PasswordEdit::All),
                };
                self.provision(auth, state, &token, count, edit)
            }
            AuthCommand::SipAgent {
                generation,
                address,
                registered,
                extension,
                action,
                call,
                value,
            } => {
                let Some(cfg) = &state.config else {
                    return Ok(json!({"disabled":true}));
                };
                let policy = &cfg.policy;
                let ring = policy.mask(|line| line.ring);
                let outbound = policy.mask(|line| line.outbound);
                if action == "poll" && value != "lines-v1" && policy.lines.iter().any(|l| !l.ring) {
                    // A legacy agent cannot filter the caller ID or INVITEs.
                    return Err(Error::Forbidden);
                }
                let seed = Zeroizing::new(cfg.seed);
                let mut core = Core {
                    expected_line: None,
                    observed_sim: None,
                    nas_scope: false,
                    metrics: None,
                    auth,
                    seed: Some(&seed),
                    session: &mut state.session,
                    baselines: &mut HashMap::new(),
                    sender: None,
                    calls: Some(self.calls.as_ref()),
                    book: &mut state.book,
                    runtime: &tokio::runtime::Handle::current(),
                };
                let token = core.token().map_err(|_| Error::Forbidden)?;
                if generation != cfg.generation {
                    if action != "poll" {
                        return Err(Error::Forbidden);
                    }
                    return Ok(
                        json!({"generation":cfg.generation,"passwords":cfg.passwords,"ring":ring,"outbound":outbound}),
                    );
                }
                let ext = extension.to_string();
                if extension != 0 && !(201..=200 + cfg.passwords.len() as u16).contains(&extension)
                {
                    return Err(Error::Forbidden);
                }
                let owned = |b: &CallBook| {
                    b.lease
                        .as_ref()
                        .is_some_and(|(e, l, _)| *e == ext && l.call_id == call)
                };
                if action == "poll" {
                    state.report = Some((Instant::now(), address, registered));
                    if registered == 0 && call.is_empty() && core.book.lease.is_none() {
                        return Ok(json!({"live":[],"ring":ring,"outbound":outbound}));
                    }
                    let Ok((live, _)) = core.calls_for(&ext, 0, |l| l.call_id == call) else {
                        return Ok(json!({"unknown":true}));
                    };
                    if core
                        .book
                        .lease
                        .as_ref()
                        .is_some_and(|(_, l, _)| !live.iter().any(|c| c.id == l.call_id))
                    {
                        core.book.lease = None;
                    }
                    return Ok(
                        json!({"owned":owned(core.book),"ring":ring,"outbound":outbound,"live":live.iter().map(|c|json!({"id":c.id,"number":c.number,"incoming":c.incoming,"ringing":c.phase==Phase::Ringing,"active":c.phase==Phase::Active})).collect::<Vec<_>>()}),
                    );
                }
                if extension == 0 {
                    return Err(Error::Forbidden);
                }
                let line = &policy.lines[usize::from(extension - 201)];
                if (action == "dial" && !line.outbound) || (action == "answer" && !line.ring) {
                    return Err(Error::Forbidden);
                }
                if action == "media" || action == "check" {
                    if !owned(core.book) {
                        return Err(Error::Forbidden);
                    }
                    let lease = core.book.lease.as_ref().ok_or(Error::Forbidden)?.1.clone();
                    if !core
                        .call(AuthCommand::CheckMediaLease {
                            token: token.to_string(),
                            lease: lease.clone(),
                        })
                        .is_ok_and(|v| v["media_lease_valid"] == true)
                    {
                        return Err(Error::Forbidden);
                    }
                    if action == "check" {
                        return Ok(json!({"ok":true}));
                    }
                    let peer_key = random()?;
                    let credentials = core
                        .call(AuthCommand::IssueMedia {
                            token: token.to_string(),
                            lease,
                            peer_key,
                        })
                        .map_err(|_| Error::Forbidden)?;
                    let credentials: rustsimhub_media::protocol::Credentials =
                        serde_json::from_value(credentials).map_err(|_| Error::Forbidden)?;
                    if credentials.peer_key != peer_key {
                        return Err(Error::Forbidden);
                    }
                    return Ok(json!({"credentials":credentials,"session":hex(&random::<16>()?)}));
                }
                let request = hex(&random::<16>()?);
                if action == "dial" || action == "answer" {
                    if core.book.lease.is_some() {
                        return Err(Error::Busy);
                    }
                    let (live, _) = core
                        .calls_for(&ext, 0, |_| false)
                        .map_err(|_| Error::Busy)?;
                    if action == "dial" {
                        if !live.is_empty() {
                            return Err(Error::Busy);
                        }
                        let c = core
                            .dial(&ext, &value, &request)
                            .map_err(|_| Error::Forbidden)?;
                        return Ok(json!({"call":c.id}));
                    }
                    if live.len() != 1
                        || live[0].id != call
                        || !live[0].incoming
                        || live[0].phase != Phase::Ringing
                    {
                        return Err(Error::Forbidden);
                    }
                }
                let op = match action.as_str() {
                    "answer" => CallAction::Answer,
                    "digit" if value.len() == 1 && "0123456789*#".contains(&value) => {
                        CallAction::Dtmf(value.chars().next().ok_or(Error::InvalidInput)?)
                    }
                    "hangup" => CallAction::Hangup,
                    _ => return Err(Error::InvalidInput),
                };
                core.call_action(&ext, &call, op, &request)
                    .map_err(|_| Error::Forbidden)?;
                Ok(json!({"ok":true}))
            }
            _ => Err(Error::Forbidden),
        }
    }
}
