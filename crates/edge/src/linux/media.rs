// SPDX-License-Identifier: AGPL-3.0-only
//! Authenticated signaling. Core credentials and actual peer keys never cross HTTP.
use super::*;
use axum::extract::Extension;
use rustsimhub_domain::CallLease;
use rustsimhub_media::remote_worker as relay;
use rustsimhub_media::worker::{self as wire, Command, Phase, Snapshot};
use serde::Serialize;
use std::{
    net::IpAddr,
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy)]
pub(super) struct Connection {
    pub peer: IpAddr,
    pub local: IpAddr,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestBody {
    protocol: u16,
    id: String,
    token: String,
    lease: Option<CallLease>,
    command: Action,
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    /// Relay access for the browser's own side, before it makes its offer.
    Relay {
        session: String,
    },
    Connect {
        session: String,
        offer: String,
        #[serde(default)]
        relay: bool,
    },
    Prepare {
        session: String,
        offer: String,
        #[serde(default)]
        relay: bool,
    },
    Poll {
        session: String,
    },
    Activate {
        session: String,
    },
    Stop {
        session: String,
    },
}
impl Action {
    fn session(&self) -> &str {
        match self {
            Self::Relay { session }
            | Self::Connect { session, .. }
            | Self::Prepare { session, .. }
            | Self::Poll { session }
            | Self::Activate { session }
            | Self::Stop { session } => session,
        }
    }
}
struct Slot {
    session: String,
    binding: String,
    peer: IpAddr,
    local: IpAddr,
    offer_hash: [u8; 32],
    activation_started: bool,
    preflight_until: Option<Instant>,
    /// The browser asked to close it; whoever comes next need not wait for the reaper.
    stopped: bool,
    /// The one connection that owns a relayed session. Local sessions have none.
    relay: Option<relay::Client>,
}
impl Slot {
    async fn exchange(&mut self, bridge: &Bridge, command: Command) -> Result<Snapshot> {
        let Some(client) = &mut self.relay else {
            return bridge.exchange(command).await;
        };
        let command = match command {
            Command::Inspect { session } => relay::Command::Inspect { session },
            Command::Authorize {
                session,
                credentials,
            } => relay::Command::Authorize {
                session,
                credentials,
            },
            Command::Stop { session } => relay::Command::Stop { session },
            Command::Prepare { .. } | Command::StopAll { .. } => return Err("media refused"),
        };
        let reply = client
            .exchange(command)
            .await
            .map_err(|_| "media unavailable")?;
        reply.result.map(local).map_err(|_| "media refused")
    }
    async fn stop(&mut self, bridge: &Bridge) {
        self.stopped = true;
        let session = self.session.clone();
        let _ = self.exchange(bridge, Command::Stop { session }).await;
    }
    /// Stops the session and briefly waits until it has let go of the sound
    /// device. False leaves the caller to refuse instead of racing it.
    async fn release(&mut self, bridge: &Bridge) -> bool {
        self.stop(bridge).await;
        match self.relay.take() {
            Some(client) => client.finished().await,
            None => bridge.closed(&self.session).await,
        }
    }
    /// Whether the worker has ended this session.
    async fn ended(&mut self, bridge: &Bridge) -> bool {
        let session = self.session.clone();
        if self.relay.is_some() {
            // Its connection is the session: no answer means both are gone.
            return self
                .exchange(bridge, Command::Inspect { session })
                .await
                .map_or(true, |s| s.phase == Phase::Closed);
        }
        bridge
            .raw(Command::Inspect { session })
            .await
            .is_ok_and(|reply| closed(&reply))
    }
}
fn closed(reply: &wire::Reply) -> bool {
    match &reply.result {
        Ok(snapshot) => snapshot.phase == Phase::Closed,
        Err(failure) => matches!(failure, wire::Failure::Closed),
    }
}
fn local(s: relay::Snapshot) -> Snapshot {
    Snapshot {
        session: s.session,
        phase: s.phase,
        peer_key: s.peer_key,
        answer: s.answer,
        pcm_opened: s.pcm_opened,
        failure: s.failure,
        counters: s.counters,
    }
}
pub(super) struct Bridge {
    path: PathBuf,
    uid: u32,
    sequence: AtomicU64,
    slot: tokio::sync::Mutex<Option<Slot>>,
    rate: Mutex<Rate>,
}
impl Bridge {
    #[cfg(test)]
    pub(super) fn isolated_pcm(path: PathBuf, uid: u32) -> Self {
        Self::with_uid(path, uid)
    }
    pub(super) fn pcm_endpoint(&self) -> Option<(PathBuf, u32)> {
        Some((self.path.parent()?.join("pcm.sock"), self.uid))
    }
    pub fn new(path: PathBuf) -> Self {
        Self::with_uid(path, 984)
    }
    fn with_uid(path: PathBuf, uid: u32) -> Self {
        Self {
            path,
            uid,
            sequence: AtomicU64::new(1),
            slot: tokio::sync::Mutex::new(None),
            rate: Mutex::new(Rate {
                since: Instant::now(),
                remaining: 120,
            }),
        }
    }
    async fn raw(&self, command: Command) -> Result<wire::Reply> {
        let id = self.sequence.fetch_add(1, Ordering::Relaxed);
        if id == 0 {
            return Err("media sequence exhausted");
        }
        wire::exchange(
            &self.path,
            self.uid,
            wire::Request {
                protocol: wire::PROTOCOL,
                id,
                command,
            },
        )
        .await
        .map_err(|_| "media unavailable")
    }
    async fn exchange(&self, command: Command) -> Result<Snapshot> {
        self.raw(command).await?.result.map_err(|_| "media refused")
    }
    /// Present only while the worker found a registered relay when it started.
    fn relay_socket(&self) -> Option<PathBuf> {
        use std::os::unix::fs::FileTypeExt;
        let path = self.path.parent()?.join("remote.sock");
        std::fs::symlink_metadata(&path)
            .is_ok_and(|m| m.file_type().is_socket())
            .then_some(path)
    }
    async fn relay_client(&self, session: &str) -> Result<relay::Client> {
        let path = self.relay_socket().ok_or("media unavailable")?;
        relay::Client::connect(&path, self.uid, session.into())
            .await
            .map_err(|_| "media unavailable")
    }
    /// A login for the browser's side. Its connection ends with the answer.
    async fn relay_access(&self, session: &str) -> Result<relay::Access> {
        let mut client = self.relay_client(session).await?;
        let reply = client
            .exchange(relay::Command::Access {
                session: session.into(),
                relay_handle: relay::RELAY.into(),
            })
            .await
            .map_err(|_| "media unavailable")?;
        let access = reply.result.map_err(|_| "media refused")?.access;
        client.finished().await;
        access.ok_or("media refused")
    }
    /// Waits for a local session's thread, which holds the only worker slot.
    async fn closed(&self, session: &str) -> bool {
        for _ in 0..20 {
            match self
                .raw(Command::Inspect {
                    session: session.into(),
                })
                .await
            {
                Ok(reply) if closed(&reply) => return true,
                Ok(_) => tokio::time::sleep(Duration::from_millis(20)).await,
                Err(_) => return false,
            }
        }
        false
    }
    pub async fn takeover(&self) -> Result<()> {
        // Dropping a relayed session's connection ends it.
        *self.slot.lock().await = None;
        let receipt = self
            .exchange(Command::StopAll {
                session: "0".repeat(32),
            })
            .await?;
        if receipt.phase != Phase::Closed || receipt.pcm_opened {
            return Err("media takeover incomplete");
        }
        Ok(())
    }
    pub async fn reap(&self) {
        let Ok(mut slot) = self.slot.try_lock() else {
            return;
        };
        if let Some(active) = slot.as_mut() {
            if active
                .preflight_until
                .is_some_and(|end| Instant::now() >= end)
            {
                active.stop(self).await;
                *slot = None;
                return;
            }
            if active.ended(self).await {
                *slot = None;
            }
        }
    }
}
#[derive(Serialize)]
struct View {
    session: String,
    phase: Phase,
    answer: Option<String>,
    pcm_opened: bool,
    failure: Option<wire::Failure>,
    counters: wire::Counters,
    /// The offer named no address we see: the browser is behind a tunnel or
    /// router, and a direct path works only if its packets get through that.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    peer_unnamed: bool,
}
impl From<Snapshot> for View {
    fn from(s: Snapshot) -> Self {
        Self {
            session: s.session,
            phase: s.phase,
            answer: s.answer,
            pcm_opened: s.pcm_opened,
            failure: s.failure,
            counters: s.counters,
            peer_unnamed: false,
        }
    }
}
async fn core(app: &App, id: &str, command: AuthCommand) -> Result<serde_json::Value> {
    let request = rustsimhub_wire::AuthRequest {
        protocol: AUTH_PROTOCOL,
        id: id.into(),
        command,
    };
    let body = serde_json::to_vec(&request).map_err(|_| "invalid media request")?;
    parse_auth_request(&body).map_err(|_| "invalid media request")?;
    let bytes = forward(app, &body, id).await?;
    let response: CoreResponse =
        serde_json::from_slice(&bytes).map_err(|_| "invalid core reply")?;
    if response.result.get("error").is_some() {
        return Err("media authorization denied");
    }
    Ok(response.result)
}
#[derive(Debug)]
enum OfferError {
    Invalid,
    NoRelayCandidate,
}
/// The certificate named by an offer that arrived over the signed-in page's own
/// TLS connection, exactly as a local session takes it from there.
fn offered_key(offer: &str) -> Option<[u8; 32]> {
    let mut found = None;
    for line in offer.lines() {
        let Some(value) = line.strip_prefix("a=fingerprint:") else {
            continue;
        };
        let digits = value.strip_prefix("sha-256 ")?;
        let mut key = [0; 32];
        if digits.len() != 95 {
            return None;
        }
        for (slot, pair) in key.iter_mut().zip(digits.split(':')) {
            if pair.len() != 2 || !pair.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            *slot = u8::from_str_radix(pair, 16).ok()?;
        }
        if found.is_some_and(|old| old != key) {
            return None;
        }
        found = Some(key);
    }
    found
}
/// Keeps the single relayed IPv4 address of an offer; the worker checks the rest.
fn offer_for_relay(offer: &str) -> std::result::Result<(String, [u8; 32]), OfferError> {
    if offer.is_empty()
        || offer.len() > relay::MAX_SDP
        || !offer.is_ascii()
        || offer.lines().count() > 160
    {
        return Err(OfferError::Invalid);
    }
    let key = offered_key(offer).ok_or(OfferError::Invalid)?;
    let mut result = String::new();
    let mut kept = 0;
    for line in offer.lines() {
        if let Some(candidate) = line.strip_prefix("a=candidate:") {
            let parts: Vec<_> = candidate.split_ascii_whitespace().collect();
            if parts.len() < 8
                || !parts[2].eq_ignore_ascii_case("udp")
                || parts[4].parse::<std::net::Ipv4Addr>().is_err()
                || parts[7] != "relay"
            {
                continue;
            }
            kept += 1;
        }
        result.push_str(line);
        result.push_str("\r\n");
    }
    if kept != 1 {
        return Err(OfferError::NoRelayCandidate);
    }
    Ok((result, key))
}

fn media_error(status: StatusCode, code: &'static str) -> Response {
    (status, axum::Json(serde_json::json!({"error":code}))).into_response()
}

// Literal host candidates must match the TLS peer. Privacy .local candidates
// map to that same peer, without resolving their names or choosing another IP.
// Behind a tunnel or router the browser cannot name the address we see. Its offer
// then goes on without one, and the worker waits for packets from that peer only.
fn offer_for_peer(offer: &str, peer: IpAddr) -> std::result::Result<(String, bool), OfferError> {
    if offer.is_empty()
        || offer.len() > wire::MAX_SDP
        || !offer.is_ascii()
        || offer.bytes().any(|b| b < 32 && !matches!(b, b'\r' | b'\n'))
    {
        return Err(OfferError::Invalid);
    }
    let mut result = String::new();
    let mut kept = 0;
    for (index, line) in offer.lines().enumerate() {
        if index >= 160 || line.len() > 1024 {
            return Err(OfferError::Invalid);
        }
        if let Some(candidate) = line.strip_prefix("a=candidate:") {
            let parts: Vec<_> = candidate.split_ascii_whitespace().collect();
            if parts.len() < 8 {
                return Err(OfferError::Invalid);
            }
            if parts[1] != "1"
                || !parts[2].eq_ignore_ascii_case("udp")
                || parts[5]
                    .parse::<u16>()
                    .ok()
                    .filter(|p| *p >= 1024)
                    .is_none()
                || parts[6] != "typ"
                || parts[7] != "host"
            {
                continue;
            }
            let mdns = parts[4].ends_with(".local")
                && parts[4].len() <= 253
                && parts[4].split('.').all(|label| {
                    !label.is_empty()
                        && label.len() <= 63
                        && label
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                });
            if parts[4].parse::<IpAddr>().ok() != Some(peer) && !mdns {
                continue;
            }
            kept += 1;
            if kept > 8 {
                return Err(OfferError::Invalid);
            }
            if mdns {
                let mut parts = parts.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
                parts[4] = peer.to_string();
                result.push_str("a=candidate:");
                result.push_str(&parts.join(" "));
                result.push_str("\r\n");
                continue;
            }
        }
        result.push_str(line);
        result.push_str("\r\n");
    }
    Ok((result, kept > 0))
}
pub(super) async fn capabilities(State(app): State<App>) -> Response {
    let remote = app
        .media
        .as_ref()
        .is_some_and(|m| m.relay_socket().is_some());
    axum::Json(serde_json::json!({"protocol":1,"enabled":app.media.is_some(),"profile":"lan_ipv4","remote_relay":remote})).into_response()
}
fn parse_media_request(body: &[u8]) -> std::result::Result<RequestBody, StatusCode> {
    if body.len() > wire::MAX_FRAME {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if body.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let text = std::str::from_utf8(body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let request: RequestBody = serde_json::from_str(text).map_err(|_| StatusCode::BAD_REQUEST)?;
    if request.protocol != 1
        || !rustsimhub_wire::valid_request_id(&request.id)
        || !hex64(&request.token)
        || !wire::session_id(request.command.session())
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    if let Action::Connect { offer, .. } | Action::Prepare { offer, .. } = &request.command {
        if offer.is_empty() || offer.len() > wire::MAX_FRAME {
            return Err(StatusCode::BAD_REQUEST);
        }
    }
    Ok(request)
}

pub(super) async fn api(
    State(app): State<App>,
    connection: Option<Extension<Connection>>,
    body: Bytes,
) -> Response {
    let Some(bridge) = app.media.as_ref() else {
        return denied(StatusCode::SERVICE_UNAVAILABLE);
    };
    if !bridge.rate.lock().is_ok_and(|mut r| r.take()) {
        return denied(StatusCode::TOO_MANY_REQUESTS);
    }
    let Some(Extension(connection)) = connection else {
        return denied(StatusCode::FORBIDDEN);
    };
    if !wire::local_ip(connection.peer) || !wire::local_ip(connection.local) {
        return denied(StatusCode::FORBIDDEN);
    }
    let request = match parse_media_request(&body) {
        Ok(request) => request,
        Err(status) => return denied(status),
    };
    // Serialize signaling, including ambiguous cancelled authorization attempts.
    // The background reaper briefly holds this same lock while inspecting the
    // worker. Wait within the existing bounded HTTP admission instead of
    // turning an ordinary inspection into a spurious busy response.
    let Ok(mut state) = timeout(Duration::from_millis(1500), bridge.slot.lock()).await else {
        eprintln!("web_media_rejected reason=slot_busy");
        return denied(StatusCode::TOO_MANY_REQUESTS);
    };
    let connecting = matches!(&request.command, Action::Connect { .. });
    let access = matches!(&request.command, Action::Relay { .. });
    // Something new, not the next step of the session that holds the slot.
    let fresh = matches!(
        &request.command,
        Action::Relay { .. } | Action::Connect { .. } | Action::Prepare { .. }
    ) && state
        .as_ref()
        .is_some_and(|s| s.session != request.command.session());
    let preflight = connecting
        || access && request.lease.is_none()
        || !access
            && !(fresh && request.lease.is_some())
            && state.as_ref().is_some_and(|s| s.preflight_until.is_some());
    if preflight && request.lease.is_some() && !matches!(&request.command, Action::Activate { .. })
    {
        return denied(StatusCode::BAD_REQUEST);
    }
    let authorization = if preflight {
        AuthCommand::CheckMediaPreflight {
            token: request.token.clone(),
        }
    } else {
        let Some(lease) = request.lease.clone() else {
            return denied(StatusCode::BAD_REQUEST);
        };
        AuthCommand::CheckMediaLease {
            token: request.token.clone(),
            lease,
        }
    };
    let binding = match core(&app, &request.id, authorization).await {
        Ok(value)
            if value[if preflight {
                "media_preflight_valid"
            } else {
                "media_lease_valid"
            }] == true =>
        {
            match value["binding"].as_str().filter(|s| hex64(s)) {
                Some(s) => s.to_owned(),
                None => return denied(StatusCode::SERVICE_UNAVAILABLE),
            }
        }
        _ => {
            eprintln!("web_media_rejected reason=core_lease");
            return denied(StatusCode::FORBIDDEN);
        }
    };
    let session = request.command.session().to_owned();
    // Only now: Core has confirmed the caller. A connection made while the phone
    // was ringing belongs to no call and must not keep out whoever controls it.
    // After a network change the same controller's earlier session is still there
    // for some seconds; Core's binding names that owner, call and control exactly.
    let replaced = fresh
        && state.as_ref().is_some_and(|s| {
            s.stopped
                || request.lease.is_some() && (s.preflight_until.is_some() || s.binding == binding)
        });
    if replaced {
        if let Some(mut old) = state.take() {
            if !old.release(bridge).await {
                *state = Some(old);
                return denied(StatusCode::CONFLICT);
            }
        }
    }
    if access {
        if state.is_some() {
            return denied(StatusCode::CONFLICT);
        }
        let Ok(access) = bridge.relay_access(&session).await else {
            return denied(StatusCode::SERVICE_UNAVAILABLE);
        };
        let url = format!("turns:{}:{}?transport=tcp", access.host, access.port);
        return axum::Json(serde_json::json!({"protocol":1,"id":request.id,"result":{
            "session":session,"phase":Phase::Closed,"pcm_opened":false,
            "relay":{"url":url,"username":access.username,"credential":access.credential,
                "expires_in_seconds":access.expires_in_seconds}}}))
        .into_response();
    }
    if let Some(active) = state.as_mut() {
        if active
            .preflight_until
            .is_some_and(|end| Instant::now() >= end)
            && active.binding == binding
            && active.peer == connection.peer
            && active.local == connection.local
        {
            let exact_session = active.session == session;
            active.stop(bridge).await;
            *state = None;
            return if exact_session {
                media_error(StatusCode::GONE, "media_preflight_expired")
            } else {
                denied(StatusCode::GONE)
            };
        }
    }
    let mut named = true;
    let result = match request.command {
        Action::Connect { offer, relay, .. } | Action::Prepare { offer, relay, .. } => {
            let hash: [u8; 32] = Sha256::digest(offer.as_bytes()).into();
            if let Some(active) = state.as_ref() {
                if active.session != session
                    || active.binding != binding
                    || active.peer != connection.peer
                    || active.local != connection.local
                    || active.offer_hash != hash
                    // A relayed answer cannot be asked for twice.
                    || relay
                    || active.relay.is_some()
                {
                    return denied(StatusCode::CONFLICT);
                }
            }
            let checked = if relay {
                offer_for_relay(&offer).map(|(offer, key)| (offer, true, Some(key)))
            } else {
                offer_for_peer(&offer, connection.peer).map(|(offer, named)| (offer, named, None))
            };
            let (offer, known, key) = match checked {
                Ok(v) => v,
                Err(OfferError::Invalid) => return denied(StatusCode::BAD_REQUEST),
                Err(OfferError::NoRelayCandidate) => {
                    return media_error(StatusCode::BAD_REQUEST, "media_no_relay_candidate");
                }
            };
            named = known;
            let mut client = None;
            if relay {
                match bridge.relay_client(&session).await {
                    Ok(connected) => client = Some(connected),
                    Err(_) => return denied(StatusCode::SERVICE_UNAVAILABLE),
                }
            }
            if state.is_none() {
                *state = Some(Slot {
                    stopped: false,
                    relay: client,
                    session: session.clone(),
                    binding,
                    peer: connection.peer,
                    local: connection.local,
                    offer_hash: hash,
                    activation_started: false,
                    preflight_until: connecting.then(|| Instant::now() + Duration::from_secs(30)),
                });
            }
            // Store ownership before sending: a lost reply must not orphan a session.
            match (key, state.as_mut().and_then(|s| s.relay.as_mut())) {
                (Some(expected_peer), Some(client)) => client
                    .exchange(relay::Command::Prepare {
                        session: session.clone(),
                        relay_handle: relay::RELAY.into(),
                        expected_peer,
                        offer,
                    })
                    .await
                    .map_err(|_| "media unavailable")
                    .and_then(|reply| reply.result.map(local).map_err(|_| "media refused")),
                _ => {
                    bridge
                        .exchange(Command::Prepare {
                            session: session.clone(),
                            peer_ip: connection.peer,
                            offer,
                            bind_ip: Some(connection.local),
                        })
                        .await
                }
            }
        }
        action => {
            let Some(active) = state.as_mut() else {
                return denied(StatusCode::CONFLICT);
            };
            if active.session != session
                || active.binding != binding
                || active.peer != connection.peer
                || active.local != connection.local
            {
                return denied(StatusCode::FORBIDDEN);
            }
            match action {
                Action::Stop { .. } => {
                    eprintln!("web_media_stop reason=client_request");
                    active.stopped = true;
                    active
                        .exchange(
                            bridge,
                            Command::Stop {
                                session: session.clone(),
                            },
                        )
                        .await
                }
                Action::Poll { .. } => {
                    active
                        .exchange(
                            bridge,
                            Command::Inspect {
                                session: session.clone(),
                            },
                        )
                        .await
                }
                Action::Activate { .. } => {
                    let Some(lease) = request.lease else {
                        return denied(StatusCode::BAD_REQUEST);
                    };
                    let snapshot = match active
                        .exchange(
                            bridge,
                            Command::Inspect {
                                session: session.clone(),
                            },
                        )
                        .await
                    {
                        Ok(v) => v,
                        Err(_) => return denied(StatusCode::SERVICE_UNAVAILABLE),
                    };
                    if active.preflight_until.is_some() && snapshot.phase != Phase::Verified {
                        return denied(StatusCode::CONFLICT);
                    }
                    if matches!(
                        snapshot.phase,
                        Phase::Authorizing | Phase::Active | Phase::Closing | Phase::Closed
                    ) {
                        Ok(snapshot)
                    } else if snapshot.phase != Phase::Verified {
                        return denied(StatusCode::CONFLICT);
                    } else if active.activation_started {
                        active.stop(bridge).await;
                        return denied(StatusCode::CONFLICT);
                    } else {
                        active.activation_started = true;
                        if active.preflight_until.is_some() {
                            // Only this exact verified transport may move from an
                            // identity/line reservation to an actual ACTIVE call.
                            let bound = core(
                                &app,
                                &request.id,
                                AuthCommand::CheckMediaLease {
                                    token: request.token.clone(),
                                    lease: lease.clone(),
                                },
                            )
                            .await;
                            match bound {
                                Ok(value)
                                    if value["media_lease_valid"] == true
                                        && value["binding"].as_str().is_some_and(hex64) =>
                                {
                                    active.binding = value["binding"].as_str().unwrap().to_owned();
                                    active.preflight_until = None;
                                }
                                _ => {
                                    active.stop(bridge).await;
                                    return denied(StatusCode::FORBIDDEN);
                                }
                            }
                        }
                        let Some(peer_key) = snapshot.peer_key else {
                            active.stop(bridge).await;
                            return denied(StatusCode::SERVICE_UNAVAILABLE);
                        };
                        let issued = core(
                            &app,
                            &request.id,
                            AuthCommand::IssueMedia {
                                token: request.token,
                                lease,
                                peer_key,
                            },
                        )
                        .await;
                        let credentials = match issued.and_then(|v| {
                            serde_json::from_value::<rustsimhub_media::protocol::Credentials>(v)
                                .map_err(|_| "invalid media grant")
                        }) {
                            Ok(c) if c.peer_key == peer_key => c,
                            _ => {
                                active.stop(bridge).await;
                                return denied(StatusCode::FORBIDDEN);
                            }
                        };
                        active
                            .exchange(
                                bridge,
                                Command::Authorize {
                                    session: session.clone(),
                                    credentials,
                                },
                            )
                            .await
                    }
                }
                Action::Relay { .. } | Action::Connect { .. } | Action::Prepare { .. } => {
                    unreachable!()
                }
            }
        }
    };
    match result {
        Ok(snapshot) => {
            let mut view = View::from(snapshot);
            view.peer_unnamed = !named;
            axum::Json(serde_json::json!({"protocol":1,"id":request.id,"result":view}))
                .into_response()
        }
        Err(_) => {
            eprintln!("web_media_stop reason=worker_exchange");
            if let Some(active) = state.as_mut() {
                active.stop(bridge).await;
            }
            denied(StatusCode::SERVICE_UNAVAILABLE)
        }
    }
}

#[cfg(test)]
mod tests;
