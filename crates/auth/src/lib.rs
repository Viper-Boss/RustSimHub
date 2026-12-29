// SPDX-License-Identifier: AGPL-3.0-only
#![forbid(unsafe_code)]
//! Serialized by core on a blocking worker. No remote-supplied clock or role.
mod client;
mod identity;
#[cfg(feature = "nkn-session-candidate")]
pub mod nkn_session;
#[cfg(feature = "recovery-grants")]
pub mod recovery_capability;
#[cfg(feature = "recovery-execution")]
mod recovery_execution;
#[cfg(feature = "recovery-grants")]
mod recovery_grants;
#[cfg(feature = "secure-session-candidate")]
pub mod secure_session;
#[cfg(target_os = "linux")]
pub mod update_health;
#[cfg(feature = "recovery-execution")]
pub use recovery_execution::{
    RecoveryExecutionAdmission, RecoveryExecutionClaim, RecoveryExecutionPending,
    RecoveryExecutionRequest, RecoveryResponseScope, RecoveryTrialAuthority, RecoveryTrialControl,
};
mod setup;
pub mod usb_nas;
pub use client::{ClientKey, ProofExpectation};
use ed25519_dalek::{Signature, VerifyingKey};
#[cfg(target_os = "linux")]
pub use identity::{lock_private_directory, publish_private_directory};
pub use identity::{read_private, write_private_new};
pub use identity::{Identity, SimFingerprinter};
use rustsimhub_policy::{allows, mask, Kind, Principal, Scope, ALL_SCOPES};
use rustsimhub_storage::Handle;
use serde::{Deserialize, Serialize};
pub use setup::{DeviceSetupContext, LocalSetup};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Io,
    Entropy,
    CorruptIdentity,
    Storage,
    Busy,
    InvalidInput,
    Forbidden,
    Expired,
    Replay,
    RecordsChanged,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "auth: {self:?}")
    }
}
impl std::error::Error for Error {}
impl From<rustsimhub_storage::Error> for Error {
    fn from(_: rustsimhub_storage::Error) -> Self {
        Self::Storage
    }
}

fn history_mutation_error(error: rustsimhub_storage::Error) -> Error {
    match error {
        rustsimhub_storage::Error::ResyncRequired | rustsimhub_storage::Error::Conflict => {
            Error::RecordsChanged
        }
        rustsimhub_storage::Error::Busy => Error::Busy,
        other => other.into(),
    }
}

const CHALLENGE_TTL: Duration = Duration::from_secs(60);
const PAIR_TTL: Duration = Duration::from_secs(300);
/// Validity of a normal authenticated Core session or signed continuation.
pub const SESSION_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const REAUTH_TTL: Duration = Duration::from_secs(300);

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Purpose {
    NasEnroll,
    Bootstrap,
    Pair,
    Login,
    SessionRenew,
    RecoverOwner,
}

/// Sign the EXACT transcript bytes, never reconstructed JSON. It binds both keys and purpose.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Challenge {
    pub id: String,
    pub transcript: Vec<u8>,
    pub device_signature: Vec<u8>,
    pub expires_in_seconds: u32,
}
#[derive(Serialize)]
struct Transcript<'a> {
    domain: &'static str,
    purpose: Purpose,
    instance: &'a str,
    challenge_id: &'a str,
    device_public_key: [u8; 32],
    client_public_key: [u8; 32],
    kind: Kind,
    scopes: u16,
    generation: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_digest: Option<[u8; 32]>,
}
struct PendingChallenge {
    challenge: Challenge,
    key: [u8; 32],
    kind: Kind,
    scopes: u16,
    generation: u64,
    purpose: Purpose,
    session_digest: Option<[u8; 32]>,
    deadline: Instant,
}
struct Pairing {
    key: [u8; 32],
    kind: Kind,
    scopes: u16,
    generation: u64,
    deadline: Instant,
}
struct Session {
    principal: Principal,
    deadline: Instant,
    authenticated: Instant,
    #[cfg(feature = "nkn-session-candidate")]
    nkn: Option<nkn_session::NknScope>,
}
/// A media grant keeps the original transport as well as the paired identity.
/// No caller-supplied channel identifier or second bearer is accepted.
#[derive(Clone)]
pub struct MediaAuthorization {
    principal: Principal,
    #[cfg(feature = "nkn-session-candidate")]
    nkn: Option<nkn_session::NknScope>,
}
impl MediaAuthorization {
    pub fn principal(&self) -> &Principal {
        &self.principal
    }
    pub fn is_live(&self) -> bool {
        #[cfg(feature = "nkn-session-candidate")]
        if let Some(scope) = &self.nkn {
            return scope.is_live();
        }
        true
    }
    /// Local binding bytes remain unchanged. Remote preflight and lease
    /// receipts are unique to the authenticated connection, even for one key.
    pub fn binding_digest(&self, context: &[u8]) -> Result<[u8; 32]> {
        if !self.is_live() {
            return Err(Error::Expired);
        }
        let hash = Sha256::new().chain_update(context);
        #[cfg(feature = "nkn-session-candidate")]
        let hash = match &self.nkn {
            Some(scope) => scope.bind_media(hash),
            None => hash,
        };
        Ok(hash.finalize().into())
    }
    #[cfg(feature = "nkn-session-candidate")]
    pub fn matches_media_source(&self, source: Option<&nkn_session::NknScope>) -> bool {
        match (&self.nkn, source) {
            (None, None) => true,
            (Some(original), Some(current)) => original.same_channel(current),
            _ => false,
        }
    }
}
/// Raw opaque token is returned once, and never Debug. Engine stores SHA-256 only.
pub struct Token(Zeroizing<String>);
impl Token {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

pub struct Auth {
    identity: Identity,
    store: Handle,
    instance: String,
    challenges: HashMap<String, PendingChallenge>,
    pairings: HashMap<String, Pairing>,
    sessions: HashMap<[u8; 32], Session>,
    window: Option<Instant>,
    budget: u32,
    refill: Instant,
    #[cfg(feature = "recovery-grants")]
    recovery: recovery_capability::State,
}
fn random_hex() -> Result<String> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(bytes.as_mut()).map_err(|_| Error::Entropy)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn key_valid(key: &[u8; 32]) -> Result<VerifyingKey> {
    let key = VerifyingKey::from_bytes(key).map_err(|_| Error::InvalidInput)?;
    if key.is_weak() {
        return Err(Error::InvalidInput);
    }
    Ok(key)
}
fn token_digest(token: &str) -> Result<[u8; 32]> {
    if token.len() != 64
        || !token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(Error::Forbidden);
    }
    Ok(Sha256::digest(token.as_bytes()).into())
}
impl Auth {
    pub fn observer_instance(&self) -> String {
        self.instance.clone()
    }
    pub fn sim_fingerprinter(&self) -> Result<SimFingerprinter> {
        self.identity.sim_fingerprinter()
    }
    pub fn sim_fingerprint(&self, iccid: &str) -> Result<[u8; 32]> {
        self.identity.sim_fingerprint(iccid)
    }
    pub fn calls(
        &mut self,
        token: &str,
        after: Option<rustsimhub_storage::InboxCursor>,
        limit: usize,
    ) -> Result<rustsimhub_storage::CallPage> {
        self.authorize(token, Scope::CallsRead)?;
        Ok(self.store.calls(after, limit)?)
    }
    pub fn nas_missed(
        &mut self,
        token: &str,
        line: u64,
        since_ms: i64,
        before: i64,
    ) -> Result<rustsimhub_storage::NasMissedPage> {
        self.authorize(token, Scope::CallsRead)?;
        Ok(self.store.nas_missed(line, since_ms, before)?)
    }
    pub fn calls_recent(
        &mut self,
        token: &str,
        before: Option<rustsimhub_storage::InboxCursor>,
        limit: usize,
    ) -> Result<rustsimhub_storage::RecentCallPage> {
        self.authorize(token, Scope::CallsRead)?;
        Ok(self.store.calls_recent(before, limit)?)
    }
    pub fn daily_activity(&mut self, token: &str) -> Result<serde_json::Value> {
        self.owner_session(token)?;
        self.authorize(token, Scope::SmsRead)?;
        self.authorize(token, Scope::CallsRead)?;
        Ok(self.store.daily_activity()?)
    }
    pub fn call_history_status(
        &mut self,
        token: &str,
    ) -> Result<rustsimhub_storage::CallHistoryStatus> {
        let owner = self.owner(token)?;
        self.authorize(token, Scope::CallsRead)?;
        Ok(self.store.call_history_status(owner)?)
    }
    pub fn hide_calls(&mut self, token: &str, ids: Vec<String>) -> Result<usize> {
        let owner = self.owner(token)?;
        self.authorize(token, Scope::CallsRead)?;
        Ok(self.store.hide_calls(owner, ids)?)
    }
    pub fn clear_call_history(
        &mut self,
        token: &str,
        through: rustsimhub_storage::InboxCursor,
        expected: usize,
    ) -> Result<usize> {
        let owner = self.owner(token)?;
        self.authorize(token, Scope::CallsRead)?;
        self.store
            .clear_call_history(owner, through, expected)
            .map_err(history_mutation_error)
    }
    pub fn call_numbers(
        &mut self,
        token: &str,
        db_epoch: String,
        records: Vec<rustsimhub_domain::CallReference>,
    ) -> Result<Vec<rustsimhub_storage::CallNumber>> {
        self.authorize(token, Scope::CallsRead)?;
        self.store
            .call_numbers(db_epoch, records)
            .map_err(history_mutation_error)
    }
    pub fn call_detail(
        &mut self,
        token: &str,
        id: String,
    ) -> Result<rustsimhub_storage::CallSummary> {
        self.authorize(token, Scope::CallsRead)?;
        Ok(self.store.call_detail(id)?)
    }
    pub fn call_events(
        &mut self,
        token: &str,
        after: Option<rustsimhub_storage::InboxCursor>,
        limit: usize,
    ) -> Result<rustsimhub_storage::CallEvents> {
        self.authorize(token, Scope::CallsRead)?;
        Ok(self.store.call_events(after, limit)?)
    }
    pub fn line_status(&mut self, token: &str) -> Result<rustsimhub_storage::LineView> {
        self.authorize(token, Scope::StatusRead)?;
        Ok(self.store.line_status()?)
    }
    pub fn current_sim_fingerprint(
        &self,
    ) -> Result<(rustsimhub_domain::LineEpoch, String, Option<[u8; 32]>)> {
        Ok(self.store.current_sim_fingerprint()?)
    }
    pub fn inbox(
        &mut self,
        token: &str,
        after: Option<rustsimhub_storage::InboxCursor>,
        limit: usize,
    ) -> Result<rustsimhub_storage::InboxPage> {
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.inbox(after, limit)?)
    }
    pub fn card_inbox(
        &mut self,
        token: &str,
        after: rustsimhub_storage::InboxCursor,
        limit: usize,
    ) -> Result<Option<([u8; 32], rustsimhub_storage::CardInbox)>> {
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.card_inbox(after, limit)?)
    }
    pub fn inbox_recent(
        &mut self,
        token: &str,
        before: Option<rustsimhub_storage::InboxCursor>,
        limit: usize,
    ) -> Result<rustsimhub_storage::RecentInboxPage> {
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.inbox_recent(before, limit)?)
    }
    pub fn sms_search(
        &mut self,
        token: &str,
        query: rustsimhub_domain::sms_search::SmsQuery,
    ) -> Result<rustsimhub_storage::SmsSearchPage> {
        self.authorize(token, Scope::SmsRead)?;
        if query.current_line.is_some() {
            self.authorize(token, Scope::StatusRead)?;
        }
        self.store.sms_search(query).map_err(|error| match error {
            rustsimhub_storage::Error::StaleLine => Error::RecordsChanged,
            other => history_mutation_error(other),
        })
    }
    pub fn sms_detail(&mut self, token: &str, id: String) -> Result<rustsimhub_storage::SmsDetail> {
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.sms_detail(id)?)
    }
    pub fn inbox_events(
        &mut self,
        token: &str,
        after: Option<rustsimhub_storage::InboxCursor>,
        limit: usize,
    ) -> Result<rustsimhub_storage::InboxEvents> {
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.inbox_events(after, limit)?)
    }
    pub fn sms_management_available(&mut self, token: &str) -> Result<bool> {
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.owner(token).is_ok())
    }
    pub fn set_sms_deleted(
        &mut self,
        token: &str,
        id: String,
        deleted: bool,
    ) -> Result<rustsimhub_storage::SmsVisibility> {
        let owner = self.owner(token)?;
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.set_sms_deleted(owner, id, deleted)?)
    }
    pub fn set_sms_deleted_batch(
        &mut self,
        token: &str,
        ids: Vec<String>,
        deleted: bool,
    ) -> Result<usize> {
        let owner = self.owner(token)?;
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.set_sms_deleted_batch(owner, ids, deleted)?)
    }
    pub fn sms_folder_status(
        &mut self,
        token: &str,
    ) -> Result<rustsimhub_storage::SmsFolderStatus> {
        let owner = self.owner(token)?;
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.sms_folder_status(owner)?)
    }
    pub fn apply_sms_folder(
        &mut self,
        token: &str,
        version: rustsimhub_storage::InboxCursor,
        head_seq: String,
        purge: bool,
    ) -> Result<u64> {
        let owner = self.owner(token)?;
        self.authorize(token, Scope::SmsRead)?;
        self.store
            .apply_sms_folder(owner, version, head_seq, purge)
            .map_err(history_mutation_error)
    }
    pub fn sms_otp_status(
        &mut self,
        token: &str,
    ) -> Result<rustsimhub_storage::SmsOtpFolderStatus> {
        let owner = self.owner(token)?;
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.sms_otp_status(owner)?)
    }
    pub fn sms_otp_recent(
        &mut self,
        token: &str,
        before: Option<rustsimhub_storage::InboxCursor>,
        limit: usize,
    ) -> Result<rustsimhub_storage::SmsOtpPage> {
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.sms_otp_recent(before, limit)?)
    }
    pub fn apply_sms_otp_folder(
        &mut self,
        token: &str,
        version: rustsimhub_storage::InboxCursor,
        head_seq: String,
        expected: u64,
    ) -> Result<u64> {
        let owner = self.owner(token)?;
        self.authorize(token, Scope::SmsRead)?;
        self.store
            .apply_sms_otp_folder(owner, version, head_seq, expected)
            .map_err(history_mutation_error)
    }
    pub fn deleted_inbox(
        &mut self,
        token: &str,
        after: Option<rustsimhub_storage::InboxCursor>,
        limit: usize,
    ) -> Result<rustsimhub_storage::InboxPage> {
        let owner = self.owner(token)?;
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.deleted_inbox(owner, after, limit)?)
    }
    pub fn deleted_sms_detail(
        &mut self,
        token: &str,
        id: String,
    ) -> Result<rustsimhub_storage::SmsDetail> {
        let owner = self.owner(token)?;
        self.authorize(token, Scope::SmsRead)?;
        Ok(self.store.deleted_sms_detail(owner, id)?)
    }
    /// Never generate a replacement seed for a DB that already has a bound identity.
    pub fn open(directory: impl AsRef<std::path::Path>, store: Handle) -> Result<Self> {
        let identity = if store.identity_public_key()?.is_some() {
            Identity::load(directory)?
        } else {
            Identity::open(directory)?
        };
        Self::new(identity, store)
    }
    pub fn new(identity: Identity, store: Handle) -> Result<Self> {
        store.bind_identity(identity.public_key())?;
        #[cfg(feature = "recovery-grants")]
        store.check_recovery_key_material(|key| key_valid(key).is_ok())?;
        Ok(Self {
            identity,
            store,
            instance: random_hex()?,
            challenges: HashMap::new(),
            pairings: HashMap::new(),
            sessions: HashMap::new(),
            window: None,
            budget: 32,
            refill: Instant::now(),
            #[cfg(feature = "recovery-grants")]
            recovery: recovery_capability::State::default(),
        })
    }
    pub fn public_key(&self) -> [u8; 32] {
        self.identity.public_key()
    }
    /// Separate optional policy files must be bound to this durable business realm.
    pub fn durable_realm(&self) -> Result<String> {
        Ok(self.store.cursor()?.db_epoch)
    }
    /// For explicit delegation only; the caller first authenticates a recent owner.
    pub fn current_principal(&self, key: [u8; 32]) -> Result<Principal> {
        self.store
            .principal(key)?
            .filter(|p| p.active)
            .ok_or(Error::Forbidden)
    }
    /// A separate legacy session authority checks its bearer before using these
    /// views. Still recheck the exact live NAS principal; no identity inferred from IPC UID.
    pub fn nas_read(
        &self,
        p: &Principal,
        entity: rustsimhub_domain::NasEntity,
        after: Option<rustsimhub_storage::InboxCursor>,
        limit: usize,
        id: Option<String>,
    ) -> Result<serde_json::Value> {
        use rustsimhub_domain::NasEntity;
        let scope = match entity {
            NasEntity::Status => Scope::StatusRead,
            NasEntity::Calls => Scope::CallsRead,
            _ => Scope::SmsRead,
        };
        if p.kind != Kind::Nas
            || !p.active
            || !allows(p.scopes, scope)
            || self.current_principal(p.public_key)? != *p
        {
            return Err(Error::Forbidden);
        }
        let value = match entity {
            NasEntity::Status => serde_json::to_value(self.store.line_status()?),
            NasEntity::Sms => serde_json::to_value(self.store.inbox(after, limit)?),
            NasEntity::Calls => serde_json::to_value(self.store.calls(after, limit)?),
            NasEntity::SmsDetail => {
                serde_json::to_value(self.store.sms_detail(id.ok_or(Error::InvalidInput)?)?)
            }
        }
        .map_err(|_| Error::InvalidInput)?;
        if self.current_principal(p.public_key)? != *p {
            return Err(Error::Forbidden);
        }
        Ok(value)
    }
    /// An explicitly approved update-only NAS can submit a signed application.
    /// It never becomes an owner, a backup operator, or a settings manager.
    pub fn upload_session(&mut self, token: &str) -> Result<Principal> {
        let p = self.authorize(token, Scope::UpdateManage)?;
        match p.kind {
            Kind::Owner if allows(p.scopes, Scope::ClientsManage) => Ok(p),
            Kind::Nas if Some(p.scopes) == mask(&[Scope::UpdateManage]) => Ok(p),
            _ => Err(Error::Forbidden),
        }
    }
    pub fn owner_session(&mut self, token: &str) -> Result<Principal> {
        let principal = self.authorize(token, Scope::ClientsManage)?;
        if principal.kind != Kind::Owner {
            return Err(Error::Forbidden);
        }
        Ok(principal)
    }
    pub fn recent_owner(&mut self, token: &str) -> Result<Principal> {
        self.owner(token)
    }
    /// Participation changes are local-only. Keep the transport check in
    /// Auth so feature unification in a consumer cannot bypass this rule.
    pub fn recent_local_owner(&mut self, token: &str) -> Result<Principal> {
        let principal = self.recent_owner(token)?;
        #[cfg(feature = "nkn-session-candidate")]
        self.nkn_root_authority(token)?.invalidate();
        Ok(principal)
    }
    /// Requires both a recent owner login and the network management scope.
    pub fn recent_network_owner(&mut self, token: &str) -> Result<Principal> {
        let owner = self.recent_owner(token)?;
        if self.authorize(token, Scope::NetworkManage)? != owner {
            return Err(Error::Forbidden);
        }
        Ok(owner)
    }
    /// Wi-Fi catalogue and trial: a recent owner, or an owner-approved, still active client
    /// holding `network.manage` at its current generation. A NAS never qualifies, whatever
    /// scopes it was approved with; every other owner-only operation keeps `owner`.
    pub fn network_manager(&mut self, token: &str) -> Result<Principal> {
        let p = self.authorize(token, Scope::NetworkManage)?;
        match p.kind {
            Kind::Owner if self.owner(token)? == p => Ok(p),
            Kind::Client => Ok(p),
            _ => Err(Error::Forbidden),
        }
    }
    fn prune(&mut self, now: Instant) {
        self.challenges.retain(|_, p| now < p.deadline);
        self.pairings.retain(|_, p| now < p.deadline);
        self.sessions.retain(|_, s| now < s.deadline);
        if self.window.is_some_and(|d| now >= d) {
            self.window = None;
        }
    }
    fn rate_limit(&mut self, now: Instant) -> Result<()> {
        let seconds = now.duration_since(self.refill).as_secs();
        if seconds > 0 {
            self.budget = (self.budget as u64 + seconds.min(32) * 8).min(32) as u32;
            self.refill = now;
        }
        if self.budget == 0 {
            return Err(Error::Busy);
        }
        self.budget -= 1;
        self.prune(now);
        Ok(())
    }
    fn challenge(
        &mut self,
        key: [u8; 32],
        kind: Kind,
        scopes: u16,
        generation: u64,
        purpose: Purpose,
    ) -> Result<Challenge> {
        self.challenge_bound(key, kind, scopes, generation, purpose, None)
    }
    fn challenge_bound(
        &mut self,
        key: [u8; 32],
        kind: Kind,
        scopes: u16,
        generation: u64,
        purpose: Purpose,
        session_digest: Option<[u8; 32]>,
    ) -> Result<Challenge> {
        self.rate_limit(Instant::now())?;
        key_valid(&key)?;
        if key == self.public_key() || self.challenges.len() >= 32 {
            return Err(Error::Forbidden);
        }
        let id = random_hex()?;
        let transcript = serde_json::to_vec(&Transcript {
            domain: "RustSimHub.Auth.v1",
            purpose,
            instance: &self.instance,
            challenge_id: &id,
            device_public_key: self.public_key(),
            client_public_key: key,
            kind,
            scopes,
            generation,
            session_digest,
        })
        .map_err(|_| Error::InvalidInput)?;
        let reply = Challenge {
            id: id.clone(),
            device_signature: self.identity.sign(&transcript),
            transcript: transcript.clone(),
            expires_in_seconds: 60,
        };
        let saved = Challenge {
            id: id.clone(),
            transcript,
            device_signature: vec![],
            expires_in_seconds: 60,
        };
        self.challenges.insert(
            id,
            PendingChallenge {
                challenge: saved,
                key,
                kind,
                scopes,
                generation,
                purpose,
                session_digest,
                deadline: Instant::now() + CHALLENGE_TTL,
            },
        );
        Ok(reply)
    }
    /// Offline provisioning primitive. Ordinary IPC denies it; an explicit
    /// LocalSetup window additionally requires the private out-of-band code.
    pub fn bootstrap_challenge(&mut self, key: [u8; 32]) -> Result<Challenge> {
        self.challenge(key, Kind::Owner, ALL_SCOPES, 0, Purpose::Bootstrap)
    }
    fn consume(
        &mut self,
        id: &str,
        signature: &[u8],
        purpose: Purpose,
    ) -> Result<PendingChallenge> {
        self.rate_limit(Instant::now())?;
        if id.len() != 64 || signature.len() != 64 {
            return Err(Error::InvalidInput);
        }
        // Take before verification: a bad proof consumes this nonce too.
        let p = self.challenges.remove(id).ok_or(Error::Replay)?;
        if p.purpose != purpose {
            return Err(Error::Forbidden);
        }
        if Instant::now() >= p.deadline {
            return Err(Error::Expired);
        }
        key_valid(&p.key)?
            .verify_strict(
                &p.challenge.transcript,
                &Signature::from_slice(signature).map_err(|_| Error::InvalidInput)?,
            )
            .map_err(|_| Error::Forbidden)?;
        Ok(p)
    }
    pub fn bootstrap_finish(&mut self, id: &str, signature: &[u8]) -> Result<Principal> {
        let p = self.consume(id, signature, Purpose::Bootstrap)?;
        Ok(self.store.bootstrap_owner(p.key)?)
    }
    /// Trusted offline tool only. There is no corresponding IPC command.
    pub fn recovery_challenge(&mut self, key: [u8; 32]) -> Result<Challenge> {
        let p = self
            .store
            .principal(key)?
            .filter(|p| p.kind == Kind::Owner && !p.active && p.scopes == ALL_SCOPES)
            .ok_or(Error::Forbidden)?;
        self.challenge(
            key,
            Kind::Owner,
            p.scopes,
            p.generation,
            Purpose::RecoverOwner,
        )
    }
    pub fn recovery_finish(&mut self, id: &str, signature: &[u8]) -> Result<Principal> {
        let proof = self.consume(id, signature, Purpose::RecoverOwner)?;
        let owner = self
            .store
            .principal(proof.key)?
            .filter(|p| {
                p.kind == Kind::Owner
                    && !p.active
                    && p.generation == proof.generation
                    && p.scopes == proof.scopes
            })
            .ok_or(Error::Forbidden)?;
        let recovered = self.store.recover_owner(owner)?;
        self.challenges.clear();
        self.pairings.clear();
        self.sessions.clear();
        self.window = None;
        Ok(recovered)
    }
    /// A one-use approval for this TLS channel only. This never issues an owner session.
    pub fn nas_challenge(&mut self, key: [u8; 32], channel: [u8; 32]) -> Result<Challenge> {
        let p = self.current_principal(key)?;
        if p.kind != Kind::Owner || !p.active {
            return Err(Error::Forbidden);
        }
        self.challenge_bound(
            key,
            p.kind,
            p.scopes,
            p.generation,
            Purpose::NasEnroll,
            Some(channel),
        )
    }
    pub fn nas_enroll(
        &mut self,
        id: &str,
        sig: &[u8],
        channel: [u8; 32],
        seed: &[u8; 32],
        scopes: &[Scope],
    ) -> Result<()> {
        let p = self.consume(id, sig, Purpose::NasEnroll)?;
        let owner = self.current_principal(p.key)?;
        if p.session_digest != Some(channel)
            || !owner.active
            || owner.kind != Kind::Owner
            || owner.generation != p.generation
            || owner.scopes != p.scopes
        {
            return Err(Error::Forbidden);
        }
        if self
            .current_principal(Self::gateway_public_key(seed))
            .is_err()
        {
            self.grant_gateway(owner, seed, scopes)?;
        }
        Ok(())
    }
    pub fn login_challenge(&mut self, key: [u8; 32]) -> Result<Challenge> {
        let p = self
            .store
            .principal(key)?
            .filter(|p| p.active)
            .ok_or(Error::Forbidden)?;
        self.challenge(key, p.kind, p.scopes, p.generation, Purpose::Login)
    }
    pub fn login_finish(&mut self, id: &str, signature: &[u8]) -> Result<Token> {
        let p = self.consume(id, signature, Purpose::Login)?;
        let current = self
            .store
            .principal(p.key)?
            .filter(|c| {
                c.active && c.generation == p.generation && c.kind == p.kind && c.scopes == p.scopes
            })
            .ok_or(Error::Forbidden)?;
        self.issue_verified_session(current)
    }
    /// Shared allocator after a private possession-proof path checked the
    /// exact durable Principal. Never called from a peer's authorization flag.
    fn issue_verified_session(&mut self, current: Principal) -> Result<Token> {
        let token = Token(Zeroizing::new(random_hex()?));
        self.register_verified_session(current, &token)?;
        Ok(token)
    }
    fn register_verified_session(&mut self, current: Principal, token: &Token) -> Result<()> {
        if self.sessions.len() >= 64 {
            return Err(Error::Busy);
        }
        let digest = token_digest(token.expose())?;
        if self.sessions.contains_key(&digest) {
            return Err(Error::Entropy);
        }
        let now = Instant::now();
        self.sessions.insert(
            digest,
            Session {
                principal: current,
                deadline: now + SESSION_TTL,
                authenticated: now,
                #[cfg(feature = "nkn-session-candidate")]
                nkn: None,
            },
        );
        Ok(())
    }
    fn session_principal(&mut self, token: &str) -> Result<Principal> {
        self.prune(Instant::now());
        let digest = token_digest(token)?;
        let session = self.sessions.get(&digest).ok_or(Error::Forbidden)?;
        #[cfg(feature = "nkn-session-candidate")]
        if let Some(scope) = &session.nkn {
            self.check_nkn_scope(scope)?;
        }
        let current = self
            .store
            .principal(session.principal.public_key)?
            .filter(|p| p.active && *p == session.principal)
            .ok_or(Error::Forbidden)?;
        Ok(current)
    }
    pub fn authorize(&mut self, token: &str, scope: Scope) -> Result<Principal> {
        let current = self.session_principal(token)?;
        if !allows(current.scopes, scope) {
            return Err(Error::Forbidden);
        }
        Ok(current)
    }
    pub fn authorize_media(&mut self, token: &str) -> Result<MediaAuthorization> {
        let principal = self.authorize(token, Scope::MediaUse)?;
        if !allows(principal.scopes, Scope::CallsControl) {
            return Err(Error::Forbidden);
        }
        Ok(MediaAuthorization {
            principal,
            #[cfg(feature = "nkn-session-candidate")]
            nkn: self
                .sessions
                .get(&token_digest(token)?)
                .ok_or(Error::Forbidden)?
                .nkn
                .clone(),
        })
    }
    /// Proof-of-key continuation, not a new interactive owner authentication.
    /// Old bearers retain their original expiry for in-flight media polls;
    /// a successor preserves owner freshness, scopes and principal generation.
    pub fn session_challenge(&mut self, token: &str) -> Result<Challenge> {
        let p = self.session_principal(token)?;
        self.challenge_bound(
            p.public_key,
            p.kind,
            p.scopes,
            p.generation,
            Purpose::SessionRenew,
            Some(token_digest(token)?),
        )
    }
    pub fn renew_session(&mut self, token: &str, id: &str, signature: &[u8]) -> Result<Token> {
        let proof = self.consume(id, signature, Purpose::SessionRenew)?;
        let digest = token_digest(token)?;
        if proof.session_digest != Some(digest) {
            return Err(Error::Forbidden);
        }
        let p = self.session_principal(token)?;
        if p.public_key != proof.key
            || p.kind != proof.kind
            || p.scopes != proof.scopes
            || p.generation != proof.generation
        {
            return Err(Error::Forbidden);
        }
        let authenticated = self
            .sessions
            .get(&digest)
            .ok_or(Error::Forbidden)?
            .authenticated;
        #[cfg(feature = "nkn-session-candidate")]
        let nkn = self
            .sessions
            .get(&digest)
            .ok_or(Error::Forbidden)?
            .nkn
            .clone();
        if self.sessions.len() >= 64 {
            return Err(Error::Busy);
        }
        let next = Token(Zeroizing::new(random_hex()?));
        let next_digest = token_digest(next.expose())?;
        if self.sessions.contains_key(&next_digest) {
            return Err(Error::Entropy);
        }
        let deadline = Instant::now() + SESSION_TTL;
        #[cfg(feature = "nkn-session-candidate")]
        let deadline = nkn
            .as_ref()
            .map_or(deadline, |scope| deadline.min(scope.deadline()));
        self.sessions.insert(
            next_digest,
            Session {
                principal: p,
                deadline,
                authenticated,
                #[cfg(feature = "nkn-session-candidate")]
                nkn,
            },
        );
        Ok(next)
    }
    fn owner(&mut self, token: &str) -> Result<Principal> {
        let p = self.owner_session(token)?;
        let s = self
            .sessions
            .get(&token_digest(token)?)
            .ok_or(Error::Forbidden)?;
        if Instant::now().duration_since(s.authenticated) >= REAUTH_TTL {
            return Err(Error::Expired);
        }
        Ok(p)
    }
    pub fn open_pairing(&mut self, owner_token: &str) -> Result<()> {
        self.owner(owner_token)?;
        // Reopening a window cancels old requests, even if their proofs were already supplied.
        self.challenges.retain(|_, p| p.purpose != Purpose::Pair);
        self.pairings.clear();
        self.window = Some(Instant::now() + PAIR_TTL);
        Ok(())
    }
    pub fn pairing_challenge(
        &mut self,
        key: [u8; 32],
        kind: Kind,
        scopes: &[Scope],
    ) -> Result<Challenge> {
        self.prune(Instant::now());
        let prior = self.store.principal(key)?;
        if self.window.is_none()
            || kind == Kind::Owner
            || prior
                .as_ref()
                .is_some_and(|p| p.active || p.kind == Kind::Owner)
        {
            return Err(Error::Forbidden);
        }
        let scopes = mask(scopes).ok_or(Error::InvalidInput)?;
        self.challenge(
            key,
            kind,
            scopes,
            prior.map(|p| p.generation).unwrap_or(0),
            Purpose::Pair,
        )
    }
    pub fn pairing_finish(&mut self, id: &str, signature: &[u8]) -> Result<String> {
        let p = self.consume(id, signature, Purpose::Pair)?;
        let deadline = self
            .window
            .filter(|d| Instant::now() < *d)
            .ok_or(Error::Expired)?;
        if self.pairings.len() >= 16 {
            return Err(Error::Busy);
        }
        let id = random_hex()?;
        self.pairings.insert(
            id.clone(),
            Pairing {
                key: p.key,
                kind: p.kind,
                scopes: p.scopes,
                generation: p.generation,
                deadline,
            },
        );
        Ok(id)
    }
    /// Approval explicitly names the public key and exact permissions shown to the owner.
    pub fn approve(
        &mut self,
        token: &str,
        id: &str,
        key: [u8; 32],
        kind: Kind,
        scopes: &[Scope],
    ) -> Result<Principal> {
        let owner = self.owner(token)?;
        let p = self.pairings.remove(id).ok_or(Error::Replay)?;
        if Instant::now() >= p.deadline || self.window.is_none() {
            return Err(Error::Expired);
        }
        if p.key != key || p.kind != kind || Some(p.scopes) != mask(scopes) {
            return Err(Error::Forbidden);
        }
        Ok(self
            .store
            .approve_client_if(owner, key, kind, p.scopes, p.generation)?)
    }
    /// The public key of a gateway whose Ed25519 seed never leaves Core.
    pub fn gateway_public_key(seed: &[u8; 32]) -> [u8; 32] {
        ed25519_dalek::SigningKey::from_bytes(seed)
            .verifying_key()
            .to_bytes()
    }
    /// A gateway that Core itself runs (AirSIM) acts as an ordinary Client:
    /// only a recent owner may create it, it holds exactly the scopes named
    /// here, and the owner revokes it like any other client.
    pub fn approve_gateway_client(
        &mut self,
        owner_token: &str,
        seed: &[u8; 32],
        scopes: &[Scope],
    ) -> Result<Principal> {
        let owner = self.owner(owner_token)?;
        self.grant_gateway(owner, seed, scopes)
    }
    fn grant_gateway(
        &mut self,
        owner: Principal,
        seed: &[u8; 32],
        scopes: &[Scope],
    ) -> Result<Principal> {
        let key = Self::gateway_public_key(seed);
        let prior = self.store.principal(key)?;
        if prior
            .as_ref()
            .is_some_and(|p| p.active || p.kind == Kind::Owner)
        {
            return Err(Error::Forbidden);
        }
        let scopes = mask(scopes).ok_or(Error::InvalidInput)?;
        Ok(self.store.approve_client_if(
            owner,
            key,
            Kind::Client,
            scopes,
            prior.map(|p| p.generation).unwrap_or(0),
        )?)
    }
    /// The ordinary login exchange, signed with the gateway's own key. Fails
    /// like any login once the owner has revoked the gateway client.
    pub fn gateway_session(&mut self, seed: &[u8; 32]) -> Result<Token> {
        use ed25519_dalek::Signer;
        let signing = ed25519_dalek::SigningKey::from_bytes(seed);
        let challenge = self.login_challenge(signing.verifying_key().to_bytes())?;
        let signature = signing.sign(&challenge.transcript);
        self.login_finish(&challenge.id, &signature.to_bytes())
    }
    pub fn revoke(&mut self, token: &str, key: [u8; 32]) -> Result<()> {
        let owner = self.owner(token)?;
        self.store.revoke_client(owner, key)?;
        self.sessions.retain(|_, s| {
            if s.principal.public_key != key {
                return true;
            }
            #[cfg(feature = "nkn-session-candidate")]
            if let Some(scope) = &s.nkn {
                scope.invalidate();
            }
            false
        });
        self.challenges.retain(|_, p| p.key != key);
        Ok(())
    }
    pub fn clients(&mut self, token: &str) -> Result<Vec<Principal>> {
        self.owner(token)?;
        Ok(self.store.principals()?)
    }
    pub fn pending_pairings(&mut self, token: &str) -> Result<Vec<PendingPairing>> {
        self.owner(token)?;
        let now = Instant::now();
        self.prune(now);
        let mut pending: Vec<_> = self
            .pairings
            .iter()
            .map(|(id, p)| PendingPairing {
                id: id.clone(),
                public_key: p.key,
                kind: p.kind,
                scopes: p.scopes,
                expires_in_seconds: p.deadline.saturating_duration_since(now).as_secs(),
            })
            .collect();
        pending.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(pending)
    }
}

#[derive(Serialize)]
pub struct PendingPairing {
    pub id: String,
    pub public_key: [u8; 32],
    pub kind: Kind,
    pub scopes: u16,
    pub expires_in_seconds: u64,
}

#[cfg(test)]
mod tests;
