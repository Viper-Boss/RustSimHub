//! Local desk phones share the cellular call arbiter, never an owner bearer.
use super::*;
use rustsimhub_airsim::Backend;
use std::time::Instant;

#[derive(Serialize, Deserialize)]
struct Config {
    seed: [u8; 32],
    generation: String,
    passwords: Vec<String>,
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
        let config: Option<Config> = if path.try_exists().map_err(|_| Error::Io)? {
            let b = rustsimhub_auth::read_private(&path, 4096).map_err(|_| Error::Storage)?;
            serde_json::from_slice(&b).map_err(|_| Error::Storage)?
        } else {
            None
        };
        if config.as_ref().is_some_and(|c| {
            !(1..=3).contains(&c.passwords.len())
                || c.generation.len() != 32
                || c.passwords.iter().any(|p| p.len() != 24)
        }) {
            return Err(Error::Storage);
        }
        Ok(Self {
            path,
            calls,
            state: Arc::new(Mutex::new(Runtime {
                config,
                ..Default::default()
            })),
        })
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
                    json!({"count":count,"address":report.map(|r|&r.1),"registered":report.map_or(0,|r|r.2)}),
                )
            }
            AuthCommand::SipConfigure { token, count } => {
                if count > 3 {
                    return Err(Error::InvalidInput);
                }
                let mut a = auth.try_lock().map_err(|_| Error::Busy)?;
                a.recent_owner(&token)?;
                if state.book.lease.is_some() {
                    return Err(Error::Busy);
                }
                let next = if count == 0 {
                    None
                } else {
                    let passwords = (0..count)
                        .map(|_| random::<12>().map(|b| hex(&b)))
                        .collect::<Result<Vec<_>, _>>()?;
                    Some(Config {
                        seed: state.config.as_ref().map(|c| c.seed).unwrap_or(random()?),
                        generation: hex(&random::<16>()?),
                        passwords,
                    })
                };
                if let Some(c) = &next {
                    if a.current_principal(Auth::gateway_public_key(&c.seed))
                        .is_err()
                    {
                        a.approve_gateway_client(
                            &token,
                            &c.seed,
                            &[
                                Scope::StatusRead,
                                Scope::CallsRead,
                                Scope::CallsControl,
                                Scope::MediaUse,
                            ],
                        )?;
                    }
                } else if let Some(c) = &state.config {
                    let key = Auth::gateway_public_key(&c.seed);
                    if a.current_principal(key).is_ok() {
                        a.revoke(&token, key)?;
                    }
                }
                let bytes = Zeroizing::new(serde_json::to_vec(&next).map_err(|_| Error::Storage)?);
                write_private(&self.path, &bytes)?;
                let reply = json!({"count":count,"passwords":next.as_ref().map(|c|&c.passwords)});
                *state = Runtime {
                    config: next,
                    ..Default::default()
                };
                Ok(reply)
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
                    return Ok(json!({"generation":cfg.generation,"passwords":cfg.passwords}));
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
                        return Ok(json!({"live":[]}));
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
                        json!({"owned":owned(core.book),"live":live.iter().map(|c|json!({"id":c.id,"number":c.number,"incoming":c.incoming,"ringing":c.phase==Phase::Ringing,"active":c.phase==Phase::Active})).collect::<Vec<_>>()}),
                    );
                }
                if extension == 0 {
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
