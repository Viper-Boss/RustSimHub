// SPDX-License-Identifier: AGPL-3.0-only
//! Transport-agnostic AirSIM gateway: pairing window, request authentication
//! and the control routes the app's Android gateway forwards. The caller owns
//! the sockets, the clock, persistence of [`State`] and the real business
//! behind [`Backend`]; nothing here opens a listener or touches a modem.
//! Ported from NasSimHub `internal/airsimgw` (control.go, pairing.go, store.go).
use crate::{
    base64url, canonical, decode_base64url, dial_proof, direct_route_proof, fresh_timestamp,
    health_proof, hex, operation_proof, valid_nonce, verify_signature, Error, OperationStatus,
    PairingSession, PcmPreface, ReplayCache, MIN_SECRET_BYTES,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use zeroize::Zeroizing;

pub const MAX_PAIRINGS: usize = 16;
pub const MAX_ACKED_MESSAGES: usize = 512;
pub const MAX_CONTROL_BODY: usize = 64 << 10;
pub const MAX_LONG_POLL_MS: u64 = 30_000;
pub const EVENT_POLL_PERIOD_MS: u64 = 400;
const HISTORY_LIMIT: usize = 20;
const MESSAGE_LIMIT: usize = 50;
const MESSAGE_LOOKBACK_MS: i64 = 7 * 24 * 3600 * 1000;
const GATEWAY_VERSION: &str = "rustsimhub-airsim/1";
const AGENT_KIND: &str = "rustsimhub";
/// The stick has one SIM; calls, messages and health name it alike.
const SLOT_ID: &str = "rustsimhub-line";
const MAX_OPERATIONS: usize = 64;

// The routes the AirSIM Android gateway forwards (VoWLANControlPolicy at
// fa53a1d, app 0.9.12) as far as the stick serves them. Everything else is
// 404 before authentication, exactly as there; that includes routes newer app
// builds probe and accept a 404 for.
const GET_ROUTES: &[&str] = &[
    "/v1/health",
    "/api/health",
    "/api/status",
    "/api/debug",
    "/api/events",
    "/api/calls/status",
    "/api/calls/events",
    "/api/calls/operation",
    "/api/calls/audio/host/config",
    "/api/push/status",
    "/api/sms",
    "/api/sms/status",
];
const POST_ROUTES: &[&str] = &[
    "/api/calls/dial",
    "/api/calls/answer",
    "/api/calls/reject",
    "/api/calls/hangup",
    "/api/calls/dtmf",
    "/api/calls/audio/mute",
    "/api/calls/audio/host/warmup",
    "/api/calls/audio/host/register",
    "/api/push/register",
    "/api/sms/send",
    "/api/sms/ack",
    "/api/read-sync",
    "/api/sms/refresh",
];

/// Only private networks may reach the gateway: this is the app's local-mode
/// protocol and has no TLS.
pub fn private_peer(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => private_peer(IpAddr::V4(v4)),
            None => {
                v6.is_loopback()
                    || (v6.segments()[0] & 0xfe00) == 0xfc00
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        },
    }
}

/// Reception as the app draws it: 0 to 4 bars and when it was measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signal {
    pub level: u8,
    pub observed_ms: i64,
}

/// What the app shows as "the phone" it is paired with.
#[derive(Debug, Clone, Default)]
pub struct Line {
    pub device_name: String,
    pub manufacturer: String,
    pub model: String,
    pub firmware: String,
    pub phone_number: String,
    pub operator: String,
    pub imei: String,
    pub iccid: String,
    pub imsi: String,
    pub signal_dbm: Option<i32>,
    pub signal: Option<Signal>,
    pub registered: bool,
    pub searching: bool,
    pub network_mode: String,
    pub band: String,
    /// Opaque Core epoch, changes on SIM replacement.
    pub line_epoch: u64,
    pub sms_supported: bool,
    pub calls_supported: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Ringing,
    Dialing,
    Connecting,
    Active,
    Ended,
}
impl Phase {
    fn live(self) -> bool {
        self != Self::Ended
    }
}

/// Times are Unix milliseconds.
#[derive(Debug, Clone)]
pub struct Call {
    pub id: String,
    pub incoming: bool,
    pub phase: Phase,
    pub number: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    /// When it was seen being answered; unknown for a call found already active.
    pub connected_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    pub missed: bool,
}

#[derive(Debug, Clone)]
pub struct Message {
    pub delivery_id: String,
    pub sender: String,
    pub content: String,
    pub outgoing: bool,
    pub timestamp_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallAction {
    Answer,
    Reject,
    Hangup,
    Dtmf(char),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    /// The pairing's authority is gone: the pairing is removed.
    Forbidden,
    NotFound,
    Conflict,
    Unavailable,
    /// A message the app may show (for example "line in use").
    Message(u16, String),
    Other,
}

/// The stick's business as seen by one authenticated pairing. Implemented by
/// Core, which runs each command through its ordinary authorization.
pub trait Backend {
    fn authorize(&mut self, pairing_id: &str) -> Result<(), BackendError>;
    fn line(&mut self, pairing_id: &str) -> Result<Line, BackendError>;
    /// Live calls, then up to `history` most recent ended calls.
    fn calls(
        &mut self,
        pairing_id: &str,
        history: usize,
    ) -> Result<(Vec<Call>, Vec<Call>), BackendError>;
    /// Observe without extending an unattended call. Only the exact call
    /// renewed by this connection's owner may be named.
    fn observe_calls(
        &mut self,
        pairing_id: &str,
        _owned_call: Option<&str>,
    ) -> Result<Vec<Call>, BackendError> {
        self.calls(pairing_id, 0).map(|(live, _)| live)
    }
    /// Read history without extending a remote call lease.
    fn observe_history(
        &mut self,
        pairing_id: &str,
        history: usize,
    ) -> Result<(Vec<Call>, Vec<Call>), BackendError> {
        self.calls(pairing_id, history)
    }
    fn dial(
        &mut self,
        pairing_id: &str,
        number: &str,
        request_id: &str,
    ) -> Result<Call, BackendError>;
    fn call_action(
        &mut self,
        pairing_id: &str,
        call_id: &str,
        action: CallAction,
        request_id: &str,
    ) -> Result<(), BackendError>;
    /// Received messages newer than `since_ms`, newest first, at most `limit`.
    fn messages(
        &mut self,
        pairing_id: &str,
        since_ms: i64,
        limit: usize,
    ) -> Result<Vec<Message>, BackendError>;
    fn sync_read(
        &mut self,
        _agent: &str,
        _since: i64,
        _body: &Value,
    ) -> Result<Value, BackendError> {
        Err(BackendError::Forbidden)
    }
    fn acknowledge(&mut self, _pairing_id: &str, _ids: &[String]) -> Result<(), BackendError> {
        Ok(())
    }
    fn require_line(&mut self, pairing_id: &str, epoch: u64) -> Result<(), BackendError> {
        if self.line(pairing_id)?.line_epoch == epoch {
            Ok(())
        } else {
            Err(BackendError::Forbidden)
        }
    }
    fn send_message(
        &mut self,
        pairing_id: &str,
        phone: &str,
        text: &str,
        request_id: &str,
    ) -> Result<(), BackendError>;
}

/// One paired iPhone. `secret` is the app's VoWLAN secret (base64url in the
/// persisted form); it is never included in [`PairingView`].
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pairing {
    pub id: String,
    secret: String,
    pub device_hint: String,
    pub created_ms: i64,
    pub last_seen_ms: i64,
    pub last_peer: String,
    acked: Vec<String>,
}
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PairingView {
    pub id: String,
    pub device_hint: String,
    pub created_ms: i64,
    pub last_seen_ms: i64,
    pub last_peer: String,
}
impl Pairing {
    fn secret(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(decode_base64url(&self.secret).unwrap_or_default())
    }
    pub fn view(&self) -> PairingView {
        PairingView {
            id: self.id.clone(),
            device_hint: self.device_hint.clone(),
            created_ms: self.created_ms,
            last_seen_ms: self.last_seen_ms,
            last_peer: self.last_peer.clone(),
        }
    }
}

/// Everything that must survive a restart. Contains secrets: the caller
/// stores it only where Core keeps its other credentials.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub format: u32,
    pub agent_id: String,
    pub pairings: Vec<Pairing>,
}
impl State {
    pub fn new() -> Result<Self, Error> {
        let mut raw = [0u8; 8];
        getrandom::fill(&mut raw).map_err(|_| Error::Random)?;
        Ok(Self {
            format: 1,
            agent_id: format!("rustsimhub-{}", hex(&raw)),
            pairings: Vec::new(),
        })
    }
    pub fn validate(&self) -> Result<(), Error> {
        let ok = self.format == 1
            && (1..=128).contains(&self.agent_id.len())
            && self
                .agent_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
            && self.pairings.len() <= MAX_PAIRINGS
            && self.pairings.iter().all(|p| {
                p.id.len() == 24
                    && p.id.bytes().all(|b| b.is_ascii_hexdigit())
                    && p.secret().len() >= MIN_SECRET_BYTES
                    && p.acked.len() <= MAX_ACKED_MESSAGES
            });
        if ok {
            Ok(())
        } else {
            Err(Error::Invalid)
        }
    }
}

/// A plain HTTP request as received on the pairing or control port.
pub struct Request<'a> {
    pub method: &'a str,
    /// The request target exactly as sent (`/path?query`): signatures cover it.
    pub target: &'a str,
    pub version: Option<&'a str>,
    pub timestamp: Option<&'a str>,
    pub nonce: Option<&'a str>,
    pub signature: Option<&'a str>,
    pub body: &'a [u8],
    pub peer: IpAddr,
}
impl Request<'_> {
    fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or("")
    }
    fn query(&self, name: &str) -> Option<&str> {
        self.target.split_once('?')?.1.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == name).then_some(value)
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub status: u16,
    pub body: Value,
}
fn reply(status: u16, body: Value) -> Response {
    Response { status, body }
}
fn fail(status: u16, code: &str) -> Response {
    reply(status, json!({ "error": code }))
}

/// A control request's outcome. A long poll that has nothing new yet is
/// handed back so the transport can wait and ask again with [`Gateway::poll`].
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Done(Response),
    Wait(Poll),
}
#[derive(Debug, Clone, PartialEq)]
pub struct Poll {
    pub pairing_id: String,
    pub after: u64,
    pub calls_only: bool,
    /// How long the app asked to wait, already capped.
    pub timeout_ms: u64,
    peer: String,
}

#[derive(Default)]
struct Watch {
    call_print: String,
    sms_print: String,
    revision: u64,
    sms_revision: u64,
}

/// Which call one dial request created. The app asks once, read-only, when
/// the dial's response was lost, and adopts the call instead of leaving it
/// running unattended. Kept in memory only: a restarted Core knows no calls.
struct Operation {
    pairing_id: String,
    operation_id: String,
    /// `None` while the outcome is not known.
    call_id: Option<String>,
}

pub struct Gateway {
    state: State,
    dirty: bool,
    enabled: bool,
    control_port: u16,
    pcm_port: u16,
    window: Option<PairingSession>,
    pairing_limit: usize,
    previous_pairing_code: Option<Zeroizing<String>>,
    replay: ReplayCache,
    watches: HashMap<String, Watch>,
    muted: HashMap<String, bool>,
    operations: VecDeque<Operation>,
}

fn random_hex(bytes: usize) -> Result<String, Error> {
    let mut raw = vec![0u8; bytes];
    getrandom::fill(&mut raw).map_err(|_| Error::Random)?;
    Ok(hex(&raw))
}

fn request_id(prefix: &str, operation_id: &str) -> String {
    if !operation_id.is_empty() && operation_id.len() <= 96 {
        return format!(
            "{prefix}{}",
            hex(&Sha256::digest(operation_id.as_bytes())[..12])
        );
    }
    format!("{prefix}{}", random_hex(12).unwrap_or_default())
}

fn fingerprint(value: &Value) -> String {
    hex(&Sha256::digest(value.to_string().as_bytes())[..16])
}

/// `2006-01-02T15:04:05.000Z` in UTC from Unix milliseconds.
pub(crate) fn iso(ms: i64) -> String {
    let ms = ms.max(0);
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // Civil-from-days (Howard Hinnant), valid for the whole positive range.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000
    )
}

fn airsim_state(call: &Call) -> &'static str {
    match call.phase {
        Phase::Ringing => "incoming",
        Phase::Dialing => "dialing",
        Phase::Connecting if call.incoming => "active",
        Phase::Connecting => "alerting",
        Phase::Active => "active",
        Phase::Ended => "ended",
    }
}

fn record(call: &Call, index: usize) -> Value {
    let state = airsim_state(call);
    let mut value = json!({
        "id": call.id, "index": index,
        "direction": if call.incoming { "incoming" } else { "outgoing" },
        "state": state, "number": call.number,
        "started_at": iso(call.created_ms), "updated_at": iso(call.updated_ms),
        "missed": call.missed, "android_id": call.id,
        "slot_index": 0, "slot_id": SLOT_ID,
    });
    if let Some(connected) = call.connected_ms {
        value["connected_at"] = iso(connected).into();
    }
    if state == "ended" {
        value["ended_at"] = iso(call.ended_ms.unwrap_or(call.updated_ms)).into();
    }
    value
}

fn cellular_state(line: &Line) -> &'static str {
    if line.registered {
        "registered"
    } else if line.searching {
        "searching"
    } else {
        "unregistered"
    }
}

/// The SMS segment count the app displays after sending.
pub fn sms_segments(text: &str) -> usize {
    let (length, single, multi) = if text.is_ascii() {
        (text.len(), 160, 153)
    } else {
        (text.chars().count(), 70, 67)
    };
    if length <= single {
        1
    } else {
        length.div_ceil(multi)
    }
}

/// A 4 to 8 digit code from a message that says it carries one.
pub fn verification_code(content: &str) -> Option<&str> {
    let lower = content.to_lowercase();
    if !["验证码", "校验码", "動態碼"]
        .iter()
        .any(|k| content.contains(k))
        && !lower.contains("code")
    {
        return None;
    }
    let mut start = None;
    for (index, character) in content.char_indices().chain([(content.len(), ' ')]) {
        match (character.is_ascii_digit(), start) {
            (true, None) => start = Some(index),
            (true, Some(_)) => {}
            (false, Some(begin)) => {
                if (4..=8).contains(&(index - begin)) {
                    return Some(&content[begin..index]);
                }
                start = None;
            }
            (false, None) => {}
        }
    }
    None
}

fn device_hint(device_id: &str) -> String {
    let id = device_id.trim();
    match id.len().checked_sub(4).and_then(|at| id.get(at..)) {
        Some(hint) if hint.bytes().all(|b| b.is_ascii_graphic()) => hint.to_owned(),
        _ => String::new(),
    }
}

/// The pairing ID of an app installation that names itself (a UUID). Pairing
/// it again yields the same ID, so the earlier pairing is replaced without a
/// new field in the stored state, which an older build would refuse to read.
fn installation_id(agent_id: &str, client_id: &str) -> Option<String> {
    let valid = client_id.len() == 36
        && client_id.bytes().enumerate().all(|(index, b)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        });
    valid.then(|| {
        let text = format!("{agent_id}\n{}", client_id.to_ascii_lowercase());
        hex(&Sha256::digest(text.as_bytes())[..12])
    })
}

fn valid_operation_id(id: &str) -> bool {
    (1..=128).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic())
}

/// Whether a dial was certainly not placed. Everything else may have reached
/// the modem and must stay "unknown".
fn refused(error: &BackendError) -> bool {
    match error {
        BackendError::Forbidden | BackendError::NotFound | BackendError::Conflict => true,
        BackendError::Message(status, _) => (400..500).contains(status),
        BackendError::Unavailable | BackendError::Other => false,
    }
}

fn backend_error(error: BackendError) -> Response {
    match error {
        BackendError::Forbidden => fail(403, "forbidden"),
        BackendError::NotFound => fail(404, "call_not_found"),
        BackendError::Conflict => fail(409, "conflict"),
        BackendError::Unavailable => fail(503, "unavailable"),
        BackendError::Message(status, message) => fail(status, &message),
        BackendError::Other => fail(502, "agent_unavailable"),
    }
}

macro_rules! backend {
    ($call:expr) => {
        match $call {
            Ok(value) => value,
            Err(error) => return Outcome::Done(backend_error(error)),
        }
    };
}

impl Gateway {
    pub fn new(state: State, control_port: u16, pcm_port: u16) -> Result<Self, Error> {
        state.validate()?;
        Ok(Self {
            state,
            dirty: false,
            enabled: false,
            control_port,
            pcm_port,
            window: None,
            pairing_limit: MAX_PAIRINGS,
            previous_pairing_code: None,
            replay: ReplayCache::default(),
            watches: HashMap::new(),
            muted: HashMap::new(),
            operations: VecDeque::new(),
        })
    }
    /// NasSimHub has one durable peer. Reopening the code window cannot replace it.
    pub fn require_single_pairing(&mut self) -> Result<(), Error> {
        if self.state.pairings.len() > 1 {
            return Err(Error::Invalid);
        }
        self.pairing_limit = 1;
        Ok(())
    }
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.window = None;
        }
    }
    pub fn enabled(&self) -> bool {
        self.enabled
    }
    pub fn agent_id(&self) -> &str {
        &self.state.agent_id
    }
    pub fn pairings(&self) -> Vec<PairingView> {
        self.state.pairings.iter().map(Pairing::view).collect()
    }
    /// The state to persist, when it changed since the last call.
    pub fn take_dirty(&mut self) -> Option<&State> {
        std::mem::take(&mut self.dirty).then_some(&self.state)
    }
    /// Forces the next [`Gateway::take_dirty`] to return the state, for a
    /// caller that stores its own settings in the same file.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }
    pub fn muted(&self, pairing_id: &str) -> bool {
        self.muted.get(pairing_id).copied().unwrap_or(false)
    }

    /// Opens a fresh pairing window and returns `(code, expires_at)` for the
    /// owner's page. Any earlier window is replaced.
    pub fn open_window(&mut self, now: i64) -> Result<(String, i64), Error> {
        if !self.enabled || (self.pairing_limit == 1 && !self.state.pairings.is_empty()) {
            return Err(Error::Invalid);
        }
        let mut session = PairingSession::new(now)?;
        if self.pairing_limit == 1 {
            if self
                .previous_pairing_code
                .as_deref()
                .is_some_and(|code| code == session.code())
            {
                session = PairingSession::new(now)?;
                if self
                    .previous_pairing_code
                    .as_deref()
                    .is_some_and(|code| code == session.code())
                {
                    return Err(Error::Random);
                }
            }
            self.previous_pairing_code = Some(Zeroizing::new(session.code().to_owned()));
        }
        let shown = (session.code().to_owned(), session.expires_at());
        self.window = Some(session);
        Ok(shown)
    }
    pub fn close_window(&mut self) {
        self.window = None;
    }
    /// Seconds left in the open window, if any.
    pub fn window_remaining(&mut self, now: i64) -> Option<i64> {
        if self.window.as_ref().is_some_and(|w| now > w.expires_at()) {
            self.window = None;
        }
        self.window.as_ref().map(|w| w.expires_at() - now)
    }
    /// Removes a pairing; its signatures stop verifying at once.
    pub fn revoke(&mut self, pairing_id: &str) -> bool {
        let before = self.state.pairings.len();
        self.state.pairings.retain(|p| p.id != pairing_id);
        self.watches.remove(pairing_id);
        self.muted.remove(pairing_id);
        self.operations.retain(|o| o.pairing_id != pairing_id);
        let removed = self.state.pairings.len() != before;
        if removed && self.pairing_limit == 1 {
            self.close_window();
        }
        self.dirty |= removed;
        removed
    }

    /// The pairing port: `GET /pair/v1/info` and `POST /pair/v1/claim`.
    pub fn pairing(&mut self, request: &Request<'_>, now_ms: i64) -> Response {
        self.pairing_during(request, now_ms, None)
    }
    /// The same while the pairing `controlling` runs a call: pairing that
    /// phone again is refused, because it would cut the call off.
    pub fn pairing_during(
        &mut self,
        request: &Request<'_>,
        now_ms: i64,
        controlling: Option<&str>,
    ) -> Response {
        if !private_peer(request.peer) {
            return fail(403, "private_network_required");
        }
        let now = now_ms.div_euclid(1000);
        if !self.enabled || self.window_remaining(now).is_none() {
            // Also when no window was ever opened: the app then tells the user
            // to start pairing again, which is the fix.
            return fail(410, "pairing_expired");
        }
        match (request.method, request.path()) {
            ("GET", "/pair/v1/info") => {
                let window = self.window.as_ref().expect("checked above");
                let mut info = json!({
                    "product": "airsim-pair", "version": 1, "session_id": window.id(),
                    "server_public_key": base64url(&window.public_key()),
                    "expires_at": window.expires_at() * 1000, "server_time": now_ms,
                });
                // Only then does the app name its installation when it claims.
                // The one NAS peer is replaced by its owner, never by a claim.
                if self.pairing_limit != 1 {
                    info["capabilities"] = json!({"pairing_client_id": 1});
                }
                reply(200, info)
            }
            ("POST", "/pair/v1/claim") => self.claim(request, now_ms, controlling),
            _ => fail(404, "not_found"),
        }
    }

    fn claim(&mut self, request: &Request<'_>, now_ms: i64, controlling: Option<&str>) -> Response {
        #[derive(Deserialize)]
        struct Claim {
            version: i64,
            session_id: String,
            client_public_key: String,
            sealed_registration: String,
        }
        if request.body.len() > MAX_CONTROL_BODY {
            return fail(400, "bad_request");
        }
        let window = self.window.as_mut().expect("caller checked the window");
        let claim = match serde_json::from_slice::<Claim>(request.body) {
            Ok(claim) if claim.version == 1 && claim.session_id == window.id() => claim,
            _ => return fail(400, "invalid_session"),
        };
        let (Ok(client_key), Ok(sealed)) = (
            decode_base64url(&claim.client_public_key),
            decode_base64url(&claim.sealed_registration),
        ) else {
            return fail(401, "pairing_auth_failed");
        };
        let plaintext = match window.open(&client_key, &sealed, now_ms.div_euclid(1000)) {
            Ok(plaintext) => Zeroizing::new(plaintext),
            Err(Error::PairingExpired | Error::PairingUsed) => return fail(410, "pairing_expired"),
            Err(_) => return fail(401, "pairing_auth_failed"),
        };
        // Only the secret and a display hint are kept. The push tokens and
        // relay settings in the registration belong to AirSIM's cloud relay.
        let Ok(registration) = serde_json::from_slice::<Value>(&plaintext) else {
            return fail(400, "invalid_registration");
        };
        let secret = Zeroizing::new(
            registration["vowlan_secret"]
                .as_str()
                .and_then(|s| decode_base64url(s).ok())
                .unwrap_or_default(),
        );
        if secret.len() < MIN_SECRET_BYTES {
            return fail(400, "vowlan_secret_required");
        }
        let hint = device_hint(registration["device_id"].as_str().unwrap_or(""));
        let session_id = window.id().to_owned();
        let installation = registration["pairing_client_id"]
            .as_str()
            .filter(|_| self.pairing_limit != 1)
            .and_then(|client| installation_id(&self.state.agent_id, client));
        let replaces = self
            .state
            .pairings
            .iter()
            .any(|p| Some(&p.id) == installation.as_ref());
        if replaces && controlling == installation.as_deref() {
            return fail(409, "call_in_progress");
        }
        if !replaces && self.state.pairings.len() >= self.pairing_limit {
            return fail(409, "too_many_paired_devices");
        }
        let Some(id) = installation.or_else(|| random_hex(12).ok()) else {
            return fail(500, "pairing_store_failed");
        };
        self.revoke(&id);
        self.window = None;
        self.state.pairings.push(Pairing {
            id,
            secret: base64url(&secret),
            device_hint: hint.clone(),
            created_ms: now_ms,
            last_seen_ms: now_ms,
            last_peer: request.peer.to_string(),
            acked: Vec::new(),
        });
        self.dirty = true;
        let mut result = json!({
            "configured": true, "agent_id": self.state.agent_id,
            "control_port": self.control_port, "pcm_port": self.pcm_port,
            "route_proof": direct_route_proof(&secret, &session_id, &claim.client_public_key,
                &self.state.agent_id, self.control_port, self.pcm_port),
        });
        if !hint.is_empty() {
            result["device_id_hint"] = hint.into();
        }
        reply(200, result)
    }

    /// Finds the paired iPhone whose secret signed the request.
    fn authenticate(
        &mut self,
        request: &Request<'_>,
        now: i64,
    ) -> Option<(usize, Zeroizing<Vec<u8>>, String)> {
        if request.version != Some("1") {
            return None;
        }
        let raw = request.timestamp?;
        if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let timestamp: i64 = raw.parse().ok()?;
        let (nonce, signature) = (request.nonce?, request.signature?);
        if !fresh_timestamp(timestamp, now) || !valid_nonce(nonce) {
            return None;
        }
        let text = canonical(
            request.method,
            request.target,
            request.body,
            timestamp,
            nonce,
        );
        let index = self
            .state
            .pairings
            .iter()
            .position(|p| verify_signature(&p.secret(), signature, &text))?;
        // Only an authenticated request may spend a nonce slot.
        if !self.replay.accept(nonce, now) {
            return None;
        }
        Some((index, self.state.pairings[index].secret(), nonce.to_owned()))
    }

    /// Verifies a PCM preface line and returns the pairing it belongs to.
    pub fn authenticate_pcm(&mut self, line: &str, peer: IpAddr, now: i64) -> Option<String> {
        if !self.enabled || !private_peer(peer) {
            return None;
        }
        let preface = crate::parse_pcm_preface(line).ok()?;
        if !fresh_timestamp(preface.timestamp, now) {
            return None;
        }
        self.pcm_pairing(&preface, &crate::pcm_canonical(&preface), now)
    }

    /// The same for a preface bound to one call. Returns the pairing and the
    /// call ID it names, which the caller must hold against the call that
    /// pairing really controls.
    pub fn authenticate_pcm_call(
        &mut self,
        line: &str,
        peer: IpAddr,
        now: i64,
    ) -> Option<(String, String)> {
        if !self.enabled || !private_peer(peer) {
            return None;
        }
        let call = crate::parse_pcm_call_preface(line).ok()?;
        // The gateway gives every call one ID under both names.
        if !fresh_timestamp(call.preface.timestamp, now)
            || call.agent_id != self.state.agent_id
            || call.backend_id != call.android_id
        {
            return None;
        }
        let pairing = self.pcm_pairing(&call.preface, &crate::pcm_call_canonical(&call), now)?;
        Some((pairing, call.backend_id))
    }

    fn pcm_pairing(&mut self, preface: &PcmPreface, text: &str, now: i64) -> Option<String> {
        let id = self
            .state
            .pairings
            .iter()
            .find(|p| verify_signature(&p.secret(), &preface.signature, text))?
            .id
            .clone();
        self.replay.accept(&preface.nonce, now).then_some(id)
    }

    fn operation(&mut self, pairing_id: &str, operation_id: &str) -> Option<&mut Operation> {
        self.operations
            .iter_mut()
            .find(|o| o.pairing_id == pairing_id && o.operation_id == operation_id)
    }
    /// Remembers a dial about to be made: its outcome is unknown until reported.
    /// Returns whether this is the first attempt.
    fn begin_operation(&mut self, pairing_id: &str, operation_id: &str) -> bool {
        let first =
            valid_operation_id(operation_id) && self.operation(pairing_id, operation_id).is_none();
        if first {
            if self.operations.len() >= MAX_OPERATIONS {
                self.operations.pop_front();
            }
            self.operations.push_back(Operation {
                pairing_id: pairing_id.to_owned(),
                operation_id: operation_id.to_owned(),
                call_id: None,
            });
        }
        first
    }
    /// A first attempt that was refused is forgotten: the app then shows the
    /// original reason. A refused repeat says nothing about the first attempt,
    /// whose call may be the very one that keeps the line busy.
    fn finish_operation(
        &mut self,
        pairing_id: &str,
        operation_id: &str,
        first: bool,
        outcome: Result<&Call, &BackendError>,
    ) {
        match outcome {
            Ok(call) => {
                if let Some(known) = self.operation(pairing_id, operation_id) {
                    known.call_id = Some(call.id.clone());
                }
            }
            Err(error) if first && refused(error) => self
                .operations
                .retain(|o| o.pairing_id != pairing_id || o.operation_id != operation_id),
            Err(_) => {}
        }
    }

    fn touch(&mut self, index: usize, peer: &str, now_ms: i64) {
        let pairing = &mut self.state.pairings[index];
        // Persist at most once a minute, or when the address changes.
        if pairing.last_peer != peer || now_ms - pairing.last_seen_ms >= 60_000 {
            pairing.last_peer = peer.to_owned();
            pairing.last_seen_ms = now_ms;
            self.dirty = true;
        }
    }

    /// The control port.
    pub fn control(
        &mut self,
        request: &Request<'_>,
        now_ms: i64,
        backend: &mut dyn Backend,
    ) -> Outcome {
        let done = Outcome::Done;
        if !private_peer(request.peer) {
            return done(fail(403, "private_peer_required"));
        }
        let path = request.path().to_owned();
        let known = match request.method {
            "GET" => GET_ROUTES.contains(&path.as_str()),
            "POST" => POST_ROUTES.contains(&path.as_str()),
            _ => false,
        };
        if !known {
            return done(fail(404, "not_found"));
        }
        if request.body.len() > MAX_CONTROL_BODY {
            return done(fail(400, "bad_request"));
        }
        if !self.enabled {
            return done(fail(503, "gateway_disabled"));
        }
        let Some((index, secret, nonce)) = self.authenticate(request, now_ms.div_euclid(1000))
        else {
            return done(fail(401, "authentication_failed"));
        };
        let peer = request.peer.to_string();
        self.touch(index, &peer, now_ms);
        let id = self.state.pairings[index].id.clone();
        match backend.authorize(&id) {
            Ok(()) => {}
            Err(BackendError::Forbidden) => {
                // A disabled or missing backend must not release the NAS binding.
                if self.pairing_limit != 1 {
                    self.revoke(&id);
                }
                return done(fail(401, "authentication_failed"));
            }
            Err(BackendError::Message(_, message)) => return done(fail(503, &message)),
            Err(_) => return done(fail(503, "agent_unavailable")),
        }
        let body: Value = if request.body.is_empty() {
            Value::Null
        } else {
            match serde_json::from_slice(request.body) {
                Ok(value) => value,
                Err(_) => return done(fail(400, "bad_request")),
            }
        };
        let text = |name: &str| body[name].as_str().unwrap_or("").trim().to_owned();
        if let Some(expected) = body.get("expected_line_epoch") {
            let Some(epoch) = expected.as_u64().filter(|epoch| *epoch > 0) else {
                return done(fail(400, "invalid_line_epoch"));
            };
            backend!(backend.require_line(&id, epoch));
        }
        match path.as_str() {
            "/v1/health" => {
                let line = backend!(backend.line(&id));
                let mut slot = json!({
                    "id": SLOT_ID,
                    "label": if line.operator.trim().is_empty() { "SIM" } else { &line.operator },
                    "number": line.phone_number, "default": true, "slot_index": 0,
                    "carrier_name": line.operator,
                    "is_default_voice": true, "is_default_sms": true,
                });
                if let Some(signal) = line.signal.filter(|_| line.registered) {
                    slot["signal"] =
                        json!({"level": signal.level.min(4), "observed_at_ms": signal.observed_ms});
                }
                done(reply(
                    200,
                    json!({
                        "ok": true, "transport": "vowlan", "version": 1,
                        "agent_id": self.state.agent_id,
                        "identity_proof": health_proof(&secret, &nonce, &self.state.agent_id),
                        "canonical_call_ids": true, "agent_kind": AGENT_KIND,
                        // Without this the app ends the call when its audio breaks.
                        "call_scoped_pcm_version": 2,
                        "device_name": line.device_name, "manufacturer": line.manufacturer,
                        "model": line.model, "phone_number": line.phone_number,
                        "sim_slots": [slot],
                    }),
                ))
            }
            "/api/health" => {
                let line = backend!(backend.line(&id));
                done(reply(
                    200,
                    json!({"ok": true, "version": GATEWAY_VERSION, "control_plane": "vowlan",
                        "cellular_state": cellular_state(&line)}),
                ))
            }
            "/api/status" => {
                let line = backend!(backend.line(&id));
                let mut status = json!({
                    "imei": line.imei, "firmware": line.firmware, "iccid": line.iccid,
                    "imsi": line.imsi, "operator": line.operator,
                    "sim_inserted": !line.iccid.is_empty() || !line.imsi.is_empty(),
                    "network_mode": line.network_mode, "radio_band": line.band,
                    "cellular_state": cellular_state(&line),
                    "line_epoch": line.line_epoch,
                    "sms_supported": line.sms_supported,
                    "calls_supported": line.calls_supported,
                });
                if let Some(dbm) = line.signal_dbm {
                    status["signal_dbm"] = dbm.into();
                }
                done(reply(200, status))
            }
            "/api/events" | "/api/calls/events" => {
                let after = request
                    .query("after")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let timeout_ms = request
                    .query("timeout_ms")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(15_000)
                    .min(MAX_LONG_POLL_MS);
                let poll = Poll {
                    pairing_id: id,
                    after,
                    calls_only: path == "/api/calls/events",
                    timeout_ms,
                    peer,
                };
                match self.poll(&poll, now_ms, backend, timeout_ms == 0) {
                    Some(response) => done(response),
                    None => Outcome::Wait(poll),
                }
            }
            "/api/calls/status" if request.query("observe") == Some("1") => {
                if request.query("history") == Some("1") {
                    let (live, history) = backend!(backend.observe_history(&id, HISTORY_LIMIT));
                    let active = live
                        .iter()
                        .find(|call| call.phase.live())
                        .map(|call| record(call, 1));
                    let history: Vec<_> = history
                        .iter()
                        .enumerate()
                        .map(|(i, call)| record(call, i + 1))
                        .collect();
                    return done(reply(200, json!({"active":active,"history":history})));
                }
                let own = request.query("own").filter(|id| !id.is_empty());
                let live = backend!(backend.observe_calls(&id, own));
                let active = live
                    .iter()
                    .find(|call| call.phase.live())
                    .map(|call| record(call, 1));
                done(reply(200, json!({"active": active})))
            }
            "/api/calls/status" => {
                let status = backend!(self.snapshot(&id, now_ms, backend));
                done(reply(200, status["call"].clone()))
            }
            "/api/calls/dial" => {
                let number = text("number");
                if number.is_empty() || number.len() > 64 {
                    return done(fail(400, "number_required"));
                }
                let operation = body["operation_id"].as_str().unwrap_or("");
                let first = self.begin_operation(&id, operation);
                let outcome = backend.dial(&id, &number, &request_id("airsim-dial-", operation));
                self.finish_operation(&id, operation, first, outcome.as_ref());
                let created = backend!(outcome);
                let mut result = json!({"ok": true, "call_id": created.id});
                if !operation.is_empty() {
                    result["operation_id"] = operation.into();
                    result["android_id"] = created.id.clone().into();
                    result["backend_id"] = created.id.clone().into();
                    result["operation_proof"] =
                        dial_proof(&secret, &nonce, operation, &created.id, &created.id).into();
                }
                done(reply(200, result))
            }
            "/api/calls/operation" => {
                let operation = request.query("operation_id").unwrap_or("").to_owned();
                let Some(known) = self.operation(&id, &operation) else {
                    return done(fail(404, "operation_not_found"));
                };
                let call_id = known.call_id.clone();
                let mut state = "unknown".to_owned();
                let mut ended_at = String::new();
                if let Some(wanted) = &call_id {
                    // Looking a call up must not extend its lease.
                    let (live, history) = backend!(backend.observe_history(&id, HISTORY_LIMIT));
                    if let Some(call) = live.iter().chain(&history).find(|c| &c.id == wanted) {
                        let found = record(call, 1);
                        state = airsim_state(call).to_owned();
                        ended_at = found["ended_at"].as_str().unwrap_or("").to_owned();
                    }
                }
                let backend_id = call_id.as_deref().unwrap_or("");
                let status = OperationStatus {
                    operation_id: &operation,
                    status: if call_id.is_some() {
                        "confirmed"
                    } else {
                        "unknown"
                    },
                    android_id: backend_id,
                    backend_id,
                    call_state: &state,
                    ended_at: &ended_at,
                };
                let mut result = json!({
                    "version": 1, "agent_id": self.state.agent_id, "operation_id": operation,
                    "status": status.status, "call_state": state,
                    "status_proof": operation_proof(&secret, &nonce, &self.state.agent_id, &status),
                });
                if !ended_at.is_empty() {
                    result["ended_at"] = ended_at.clone().into();
                }
                if call_id.is_some() {
                    result["android_id"] = backend_id.into();
                    result["backend_id"] = backend_id.into();
                    result["operation_proof"] =
                        dial_proof(&secret, &nonce, &operation, backend_id, backend_id).into();
                }
                done(reply(200, result))
            }
            "/api/calls/answer" | "/api/calls/reject" | "/api/calls/hangup" | "/api/calls/dtmf" => {
                let verb = path.rsplit('/').next().unwrap_or("");
                let wanted = text("call_id");
                let (live, _) = backend!(backend.calls(&id, 0));
                // The call the app names, or else the line's one live call.
                let target = live
                    .iter()
                    .find(|c| c.phase.live() && (wanted.is_empty() || wanted == c.id));
                let Some(target) = target else {
                    return done(if verb == "hangup" || verb == "reject" {
                        // Already gone: hanging up is idempotent for the app.
                        reply(200, json!({"ok": true, "rejected": verb == "reject"}))
                    } else {
                        fail(404, "no_active_call")
                    });
                };
                let action = match verb {
                    "answer" => CallAction::Answer,
                    "reject" if target.phase == Phase::Ringing => CallAction::Reject,
                    "reject" | "hangup" => CallAction::Hangup,
                    _ => {
                        let digit = text("digit");
                        let mut characters = digit.chars();
                        match (characters.next(), characters.next()) {
                            (Some(d), None) if "0123456789*#ABCD".contains(d) => {
                                CallAction::Dtmf(d)
                            }
                            _ => return done(fail(400, "invalid_digit")),
                        }
                    }
                };
                backend!(backend.call_action(
                    &id,
                    &target.id,
                    action,
                    &request_id(&format!("airsim-{verb}-"), "")
                ));
                done(reply(
                    200,
                    if verb == "reject" {
                        json!({"rejected": true})
                    } else {
                        json!({"ok": true})
                    },
                ))
            }
            "/api/calls/audio/mute" => {
                let muted = body["muted"].as_bool().unwrap_or(false);
                self.muted.insert(id, muted);
                done(reply(200, json!({"muted": muted})))
            }
            "/api/calls/audio/host/warmup"
            | "/api/calls/audio/host/register"
            | "/api/sms/refresh" => done(reply(200, json!({"ok": true}))),
            "/api/calls/audio/host/config" => done(reply(
                200,
                json!({"vendor_id": 0, "product_id": 0, "location_id": 0,
                    "route_ready": true, "route_running": false}),
            )),
            "/api/push/status" => done(reply(
                200,
                json!({"configured": true, "call_push_ready": false, "message_push_ready": false,
                    "local_mode": true, "cloud_enabled": false, "relay_url": "", "last_error": ""}),
            )),
            // Push needs AirSIM's cloud relay. The local pairing keeps working
            // while the app is open or kept alive in the background.
            "/api/push/register" => done(reply(200, json!({"configured": true}))),
            "/api/sms" => {
                let pending = backend!(self.pending(&id, now_ms, backend));
                let list: Vec<Value> = pending
                    .iter()
                    .map(|m| {
                        let mut item = json!({
                            "sender": m.sender, "content": m.content,
                            "timestamp": iso(m.timestamp_ms), "delivery_id": m.delivery_id,
                            "direction": "incoming",
                            "sim_slot": "SIM 1", "sim_account": SLOT_ID,
                        });
                        if let Some(code) = verification_code(&m.content) {
                            item["code"] = code.into();
                        }
                        item
                    })
                    .collect();
                done(reply(200, Value::Array(list)))
            }
            "/api/sms/status" => {
                let pending = backend!(self.pending(&id, now_ms, backend));
                done(reply(
                    200,
                    json!({"auto_cleanup_me": false, "count": pending.len(), "last_poll_error": ""}),
                ))
            }
            "/api/read-sync" => {
                if self.pairing_limit != 1 || body.get("expected_line_epoch").is_none() {
                    return done(fail(403, "forbidden"));
                }
                let result = backend!(backend.sync_read(
                    &self.state.agent_id,
                    self.state.pairings[index].created_ms,
                    &body
                ));
                let payload = result.to_string();
                let proof = crate::sign(&secret, &format!("read-sync-v1\n{nonce}\n{payload}"));
                done(reply(200, json!({"payload":payload,"proof":proof})))
            }
            "/api/sms/ack" => {
                let ids: Vec<String> = body["ids"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str())
                            .filter(|s| !s.is_empty() && s.len() <= 128)
                            .take(MAX_ACKED_MESSAGES)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                backend!(backend.acknowledge(&id, &ids));
                let acked = &mut self.state.pairings[index].acked;
                for value in &ids {
                    if !acked.contains(value) {
                        acked.push(value.clone());
                    }
                }
                let extra = acked.len().saturating_sub(MAX_ACKED_MESSAGES);
                acked.drain(..extra);
                self.dirty = true;
                done(reply(200, json!({"acknowledged": ids.len()})))
            }
            "/api/sms/send" => {
                let phone = text("phone");
                let message = body["message"].as_str().unwrap_or("");
                if phone.is_empty()
                    || phone.len() > 64
                    || message.is_empty()
                    || message.chars().count() > 1600
                {
                    return done(fail(400, "invalid_message"));
                }
                let operation = text("operation_id");
                if !operation.is_empty()
                    && (operation.len() > 64
                        || !operation
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
                {
                    return done(fail(400, "invalid_operation_id"));
                }
                // NAS clients supply their durable operation ID. The pairing
                // ID separates entries from different authorized clients.
                let operation = if operation.is_empty() {
                    String::new()
                } else {
                    hex(&Sha256::digest(format!("{id}:{operation}").as_bytes()))
                };
                backend!(backend.send_message(
                    &id,
                    &phone,
                    message,
                    &request_id("airsim-sms-", &operation)
                ));
                done(reply(
                    200,
                    json!({"sent": true, "segments": sms_segments(message)}),
                ))
            }
            // /api/debug: the stick has its own diagnostics page.
            _ => done(fail(404, "not_found")),
        }
    }

    fn pending(
        &mut self,
        pairing_id: &str,
        now_ms: i64,
        backend: &mut dyn Backend,
    ) -> Result<Vec<Message>, BackendError> {
        let pairing = self
            .state
            .pairings
            .iter()
            .find(|p| p.id == pairing_id)
            .ok_or(BackendError::Forbidden)?;
        // Only messages that arrived after pairing, and at most a week back.
        let since = pairing.created_ms.max(now_ms - MESSAGE_LOOKBACK_MS);
        let mut messages = backend.messages(pairing_id, since, MESSAGE_LIMIT)?;
        messages.retain(|m| {
            !m.outgoing && !m.delivery_id.is_empty() && !pairing.acked.contains(&m.delivery_id)
        });
        Ok(messages)
    }

    fn snapshot(
        &mut self,
        pairing_id: &str,
        now_ms: i64,
        backend: &mut dyn Backend,
    ) -> Result<Value, BackendError> {
        let (live, history) = backend.calls(pairing_id, HISTORY_LIMIT)?;
        let pending = self.pending(pairing_id, now_ms, backend)?;
        let active = live.iter().find(|c| c.phase.live()).map(|c| record(c, 1));
        let history: Vec<Value> = history
            .iter()
            .enumerate()
            .map(|(i, c)| record(c, i + 1))
            .collect();
        let call_print = fingerprint(&json!([active, history]));
        let sms_print = fingerprint(&json!(pending
            .iter()
            .map(|m| &m.delivery_id)
            .collect::<Vec<_>>()));
        let watch = self
            .watches
            .entry(pairing_id.to_owned())
            .or_insert_with(|| {
                // A restart must not replay a revision the app already saw; the app
                // waits for "different", not "greater".
                let mut raw = [0u8; 4];
                let _ = getrandom::fill(&mut raw);
                let start = (now_ms.div_euclid(1000) as u64) << 20
                    | u64::from(u32::from_be_bytes(raw) & 0xf_ffff);
                Watch {
                    revision: start,
                    sms_revision: start,
                    ..Watch::default()
                }
            });
        if watch.call_print != call_print {
            watch.call_print = call_print;
            watch.revision += 1;
        }
        if watch.sms_print != sms_print {
            watch.sms_print = sms_print;
            watch.sms_revision += 1;
            watch.revision += 1;
        }
        Ok(json!({
            "revision": watch.revision, "sms_revision": watch.sms_revision,
            "sms_pending": pending.len(), "sim_revision": 1,
            "call": {
                "active": active, "history": history, "polling": false, "event_driven": true,
                "poll_interval_s": 1, "last_poll_error": "", "revision": watch.revision,
            },
        }))
    }

    /// Re-evaluates a held long poll. Returns the response once something
    /// changed since `after`, or when `expired` says the wait is over; `None`
    /// means keep waiting and call again after [`EVENT_POLL_PERIOD_MS`].
    pub fn poll(
        &mut self,
        poll: &Poll,
        now_ms: i64,
        backend: &mut dyn Backend,
        expired: bool,
    ) -> Option<Response> {
        let Some(index) = self
            .state
            .pairings
            .iter()
            .position(|p| p.id == poll.pairing_id)
        else {
            // Revoked while waiting.
            return Some(fail(401, "authentication_failed"));
        };
        if !self.enabled {
            return Some(fail(503, "gateway_disabled"));
        }
        // A phone holding a long poll is still here.
        self.touch(index, &poll.peer, now_ms);
        let status = match self.snapshot(&poll.pairing_id, now_ms, backend) {
            Ok(status) => status,
            Err(error) => return Some(backend_error(error)),
        };
        let changed = poll.after == 0 || status["revision"].as_u64() != Some(poll.after);
        (changed || expired).then(|| {
            reply(
                200,
                if poll.calls_only {
                    status["call"].clone()
                } else {
                    status
                },
            )
        })
    }
}

#[cfg(test)]
#[path = "gateway_tests.rs"]
mod tests;
