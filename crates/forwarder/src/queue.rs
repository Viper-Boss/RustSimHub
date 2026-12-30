// SPDX-License-Identifier: AGPL-3.0-only
use crate::{model::cursor, *};
mod rule_snapshot;
use fs2::FileExt;
pub use rule_snapshot::RuleSnapshot;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use rustsimhub_domain::{InboxCursor, LineEpoch};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    fs::{self, File, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

const APP_ID: i64 = OUTBOX_APPLICATION_ID;
const FORMAT: i64 = OUTBOX_CURRENT_FORMAT;
const NOTICE_RULE: &str = "00000000-0000-4000-8000-000000000297";
// Legacy notices use the SMS storage class, but store a private dedup key
// instead of a canonical UUID. A user can choose the same rule ID for SMS.
// Use one predicate for all receipt projections, filters and cleanup.
const IS_NOTICE: &str = "j.purpose='sms' AND j.rule_id='00000000-0000-4000-8000-000000000297'
 AND (j.message_id NOT GLOB '????????-????-????-????-????????????'
      OR j.message_id GLOB '*[^0-9a-f-]*' OR length(replace(j.message_id,'-',''))<>32)";
type CachedPolicy = ([u8; 32], Arc<Policy>);
mod call_notifications;
mod history;
mod log;
pub use log::{LogFilter, LogPage};
#[cfg(feature = "smtp-production-candidate")]
pub(crate) mod migration;
pub use history::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    InFlight,
    Confirmed,
    Failed,
    Unknown,
    Cancelled,
}
impl State {
    fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::InFlight => "in_flight",
            Self::Confirmed => "confirmed",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
            Self::Cancelled => "cancelled",
        }
    }
    fn parse(s: &str) -> Result<Self> {
        match s {
            "queued" => Ok(Self::Queued),
            "in_flight" => Ok(Self::InFlight),
            "confirmed" => Ok(Self::Confirmed),
            "failed" => Ok(Self::Failed),
            "unknown" => Ok(Self::Unknown),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(Error::Storage),
        }
    }
}
#[derive(Debug, Serialize)]
pub struct Status {
    pub enabled: bool,
    pub generation: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oldest_pending_seconds: Option<i64>,
    pub sms_today: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_confirmed_at: Option<i64>,
    pub queued: usize,
    pub in_flight: usize,
    pub unknown: usize,
    pub failed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_failure_reason: Option<crate::Failure>,
    // Intent alone is never proof that the eventual service has stopped.
    pub process_state_verified: bool,
}
/// Only counts, clock evidence and public channel kinds. A rule index
/// refers to the exact matching configuration generation, never a rule id.
/// No payload, target, credential or provider reply is sent to NAS.
#[derive(Debug, Serialize, Default, PartialEq, Eq)]
pub struct SmsDeliveryTotals {
    pub queued: u32,
    pub in_flight: u32,
    pub confirmed: u32,
    pub failed: u32,
    pub unknown: u32,
    pub cancelled: u32,
    pub last_confirmed: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_queued: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_requeued: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<usize>,
}
#[derive(Debug, Serialize)]
pub struct Receipt {
    pub seq: String,
    pub id: String,
    pub message_id: String,
    pub target_id: String,
    pub rule_id: String,
    pub generation: u64,
    pub state: State,
    pub synthetic: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub notice: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub call_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<crate::Failure>,
}

/// Deliveries of one line that need attention, without content or target.
#[derive(Debug, Serialize)]
pub struct Issue {
    pub line: u64,
    pub state: State,
    pub count: u64,
    pub latest_seq: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<crate::Failure>,
}

// Never Debug: contains the immutable destination, credentials and SMS payload.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claim {
    pub id: String,
    pub attempt_id: String,
    pub generation: u64,
    pub line: LineEpoch,
    pub request: PreparedDelivery,
    #[cfg(feature = "smtp-production-candidate")]
    pub binding: Binding,
}
impl Claim {
    pub fn stages(&self) -> &'static [Stage] {
        #[cfg(feature = "smtp-production-candidate")]
        {
            self.request.stages()
        }
        #[cfg(not(feature = "smtp-production-candidate"))]
        {
            &[Stage::BeforeConnect, Stage::BeforeTls, Stage::BeforeSubmit]
        }
    }
    pub fn https_request_mut(&mut self) -> Option<&mut PreparedRequest> {
        #[cfg(feature = "smtp-production-candidate")]
        {
            match &mut self.request {
                crate::smtp_candidate::PreparedDeliveryV1::Https { request } => Some(request),
                _ => None,
            }
        }
        #[cfg(not(feature = "smtp-production-candidate"))]
        {
            Some(&mut self.request)
        }
    }
    pub fn https_request(&self) -> Option<&PreparedRequest> {
        crate::model::https_request(&self.request)
    }
}

/// Sole writer, intended to be owned by Core's blocking actor. A worker must
/// claim through its separately authenticated bounded IPC, not open this DB.
pub struct Queue {
    // Declaration order is intentional: close SQLite before relinquishing
    // sole-writer ownership. Do not move the lock ahead of the connection.
    conn: Connection,
    _lock: WriterLock,
    binding: Binding,
    probe: Option<Probe>,
    policy_cache: RefCell<Option<CachedPolicy>>,
    history_deadlines: std::collections::HashMap<String, Instant>,
}
pub(super) struct WriterLock(pub(super) File);
impl Drop for WriterLock {
    fn drop(&mut self) {
        // close alone retains flock ownership while a dup/fork-inherited open
        // description survives. This guard's owner has stopped all DB work.
        // An independent successor's open description is not unlocked here.
        let _ = fs2::FileExt::unlock(&self.0);
    }
}
struct Probe {
    id: String,
    target: String,
    deadline: Instant,
}
struct Meta {
    generation: i64,
    enabled: bool,
    seq: i64,
    policy: Arc<Policy>,
}

fn file(path: &Path) -> Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.mode() & 0o777 != 0o600
        || m.nlink() != 1
        || m.len() > 32 * 1024 * 1024
    {
        return Err(Error::Forbidden);
    }
    Ok(f)
}
impl Queue {
    pub fn require_binding(&self, binding: &Binding) -> Result<()> {
        if binding == &self.binding {
            Ok(())
        } else {
            Err(Error::Forbidden)
        }
    }
    pub(crate) fn binding(&self) -> &Binding {
        &self.binding
    }
    /// Recheck the exact immutable in-flight request as well as its claim IDs.
    /// Called by the authenticated adapter immediately before transport writes.
    pub(crate) fn check_claim(
        &self,
        binding: &Binding,
        claim: &Claim,
        line: LineEpoch,
    ) -> Result<()> {
        #[cfg(feature = "smtp-production-candidate")]
        if claim.binding != *binding || claim.binding != self.binding {
            return Err(Error::Forbidden);
        }
        if !self.fence(binding, claim.generation)?.enabled || claim.line != line {
            return Err(Error::Stale);
        }
        let encoded = zeroize::Zeroizing::new(serde_json::to_string(&claim.request)?);
        let exact:bool=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM jobs WHERE id=? AND attempt_id=? AND generation=? AND line=? AND state='in_flight' AND request=?)",params![claim.id,claim.attempt_id,claim.generation as i64,line.0 as i64,encoded.as_str()],|r|r.get(0))?;
        if !exact {
            return Err(Error::Stale);
        }
        Ok(())
    }
    /// Existing private directory only. A mismatching Owner/realm is refused;
    /// it never silently adopts old jobs for a new owner or restored database.
    pub fn open(directory: &Path, binding: Binding) -> Result<Self> {
        binding.validate()?;
        Self::open_inner(directory, Some(binding), None)
    }
    /// Core-only reopening after restart. Reads the saved binding from this
    /// private DB, then validates against ACTUAL current Auth before adoption
    /// or recovery writes. Never initializes an absent/empty/foreign database.
    pub fn open_current(directory: &Path, auth: &rustsimhub_auth::Auth) -> Result<Self> {
        Self::open_inner(directory, None, Some(auth))
    }
    pub fn current_binding(&self, auth: &rustsimhub_auth::Auth) -> Result<Binding> {
        self.binding.check_current(auth)?;
        Ok(self.binding.clone())
    }
    fn open_inner(
        directory: &Path,
        requested: Option<Binding>,
        auth: Option<&rustsimhub_auth::Auth>,
    ) -> Result<Self> {
        let m = fs::symlink_metadata(directory)?;
        if !m.is_dir()
            || m.uid() != rustix::process::geteuid().as_raw()
            || m.mode() & 0o777 != 0o700
        {
            return Err(Error::Forbidden);
        }
        if requested.is_none() {
            fs::symlink_metadata(directory.join("outbox.sqlite3"))?;
        }
        let lock = file(&directory.join(".writer.lock"))?;
        lock.try_lock_exclusive().map_err(|_| Error::Busy)?;
        let lock = WriterLock(lock);
        for name in [
            "outbox.sqlite3-journal",
            "outbox.sqlite3-wal",
            "outbox.sqlite3-shm",
        ] {
            if directory.join(name).try_exists()? {
                file(&directory.join(name))?;
            }
        }
        let path = directory.join("outbox.sqlite3");
        file(&path)?;
        let mut conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_secs(3))?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        #[cfg(feature = "smtp-production-candidate")]
        if version != 0 && version != FORMAT {
            return Err(Error::Forbidden);
        }
        let app: i64 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let objects: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'",
            [],
            |r| r.get(0),
        )?;
        if version == 0 {
            if app != 0 || objects != 0 || requested.is_none() {
                return Err(Error::Forbidden);
            }
        } else if !(version == FORMAT || OUTBOX_MIGRATION_FORMATS.contains(&version))
            || app != APP_ID
        {
            return Err(Error::Forbidden);
        }
        let binding = match requested {
            Some(b) => b,
            None => {
                let saved: String =
                    conn.query_row("SELECT binding FROM meta WHERE singleton=1", [], |r| {
                        r.get(0)
                    })?;
                if saved.len() > 4096 {
                    return Err(Error::Storage);
                }
                let b: Binding = serde_json::from_str(&saved)?;
                b.validate()?;
                b.check_current(auth.ok_or(Error::Forbidden)?)?;
                b
            }
        };
        // DELETE mode commits by unlinking the journal. FULL does not sync that
        // unlink: after a power cut the journal can return and roll a claimed job
        // back to queued although its request was already sent. EXTRA syncs it.
        conn.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA synchronous=EXTRA;PRAGMA foreign_keys=ON;PRAGMA secure_delete=ON;PRAGMA max_page_count=8192;")?;
        let mode: String = conn.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
        if mode != "delete" {
            return Err(Error::Storage);
        }
        if version == 0 {
            let tx = conn.transaction()?;
            tx.execute_batch("CREATE TABLE meta(singleton INTEGER PRIMARY KEY CHECK(singleton=1),binding TEXT NOT NULL,generation INTEGER NOT NULL CHECK(generation>=0),enabled INTEGER NOT NULL CHECK(enabled IN(0,1)),cursor INTEGER NOT NULL CHECK(cursor>=0),policy TEXT NOT NULL) STRICT;
CREATE TABLE requests(seq INTEGER PRIMARY KEY AUTOINCREMENT,id TEXT NOT NULL UNIQUE,digest BLOB NOT NULL CHECK(length(digest)=32),generation INTEGER NOT NULL) STRICT;
CREATE TABLE jobs(seq INTEGER PRIMARY KEY AUTOINCREMENT,id TEXT NOT NULL UNIQUE,message_id TEXT NOT NULL,target_id TEXT NOT NULL,rule_id TEXT NOT NULL,generation INTEGER NOT NULL,line INTEGER NOT NULL,state TEXT NOT NULL CHECK(state IN('queued','in_flight','confirmed','failed','unknown','cancelled')),attempt_id TEXT,request TEXT,purpose TEXT NOT NULL DEFAULT 'sms' CHECK(purpose IN('sms','test')),UNIQUE(message_id,target_id,generation)) STRICT;
CREATE INDEX pending ON jobs(state,seq);")?;
            tx.execute_batch(history::SCHEMA)?;
            tx.execute(
                "INSERT INTO meta VALUES(1,?,0,0,0,?)",
                params![
                    serde_json::to_string(&binding)?,
                    serde_json::to_string(&Policy::default())?
                ],
            )?;
            tx.pragma_update(None, "application_id", APP_ID)?;
            tx.pragma_update(None, "user_version", FORMAT)?;
            tx.commit()?;
        }
        let saved: String =
            conn.query_row("SELECT binding FROM meta WHERE singleton=1", [], |r| {
                r.get(0)
            })?;
        if saved.len() > 4096 || serde_json::from_str::<Binding>(&saved)? != binding {
            return Err(Error::Forbidden);
        }
        let integrity: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if integrity != "ok" {
            return Err(Error::Storage);
        }
        // Binding and integrity checks precede migration. Existing delivery
        // bodies/cursors are untouched; version 1 cannot interpret new tests.
        if !cfg!(feature = "smtp-production-candidate")
            && OUTBOX_MIGRATION_FORMATS.contains(&version)
        {
            let tx = conn.transaction()?;
            if version == 1 {
                tx.execute_batch("ALTER TABLE jobs ADD COLUMN purpose TEXT NOT NULL DEFAULT 'sms' CHECK(purpose IN('sms','test'));")?;
            }
            tx.execute_batch(history::SCHEMA)?;
            tx.pragma_update(None, "user_version", FORMAT)?;
            tx.commit()?;
        }
        // A lost worker/Core reply is never queued for automatic delivery again.
        history::ensure_confirmation_ids(&mut conn)?;
        log::ensure(&conn)?;
        call_notifications::ensure(&conn)?;
        conn.execute(
            "UPDATE jobs SET state='unknown' WHERE state='in_flight'",
            [],
        )?;
        // A temporary OFF-state probe never resumes after Core restarts.
        // Ordinary policy and its cursor remain unchanged.
        conn.execute("UPDATE jobs SET state='cancelled',request=NULL WHERE state='queued' AND purpose='test' AND (SELECT enabled FROM meta WHERE singleton=1)=0", [])?;
        // Older versions retained the prepared payload when cancelling a reminder.
        conn.execute(
            &format!("UPDATE jobs AS j SET request=NULL WHERE state='cancelled' AND request IS NOT NULL AND {IS_NOTICE}"),
            [],
        )?;
        // A restart can only expire unconfirmed previews, never enqueue them.
        conn.execute(
            "UPDATE history_batches SET state='expired' WHERE state='prepared'",
            [],
        )?;
        let q = Self {
            conn,
            _lock: lock,
            binding,
            probe: None,
            policy_cache: RefCell::new(None),
            history_deadlines: std::collections::HashMap::new(),
        };
        q.meta()?;
        File::open(directory)?.sync_all()?;
        Ok(q)
    }
    fn fence(&self, binding: &Binding, generation: u64) -> Result<Meta> {
        if binding != &self.binding {
            return Err(Error::Forbidden);
        }
        let meta = self.meta()?;
        if meta.generation as u64 != generation {
            return Err(Error::Stale);
        }
        Ok(meta)
    }
    fn meta(&self) -> Result<Meta> {
        let (generation, enabled, seq, json): (i64, bool, i64, String) = self.conn.query_row(
            "SELECT generation,enabled,cursor,policy FROM meta WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        if json.len() > 65536 || generation < 0 || seq < 0 {
            return Err(Error::Storage);
        }
        let json = zeroize::Zeroizing::new(json);
        let hash: [u8; 32] = Sha256::digest(json.as_bytes()).into();
        let cached = self
            .policy_cache
            .borrow()
            .as_ref()
            .filter(|(saved, _)| saved == &hash)
            .map(|(_, p)| p.clone());
        let policy = match cached {
            Some(policy) => policy,
            None => {
                let policy: Policy = serde_json::from_str(&json)?;
                policy.validate()?;
                let policy = Arc::new(policy);
                *self.policy_cache.borrow_mut() = Some((hash, policy.clone()));
                policy
            }
        };
        if policy.enabled != enabled {
            return Err(Error::Storage);
        }
        let enabled = self
            .probe
            .as_ref()
            .map_or(enabled, |p| Instant::now() < p.deadline);
        Ok(Meta {
            generation,
            enabled,
            seq,
            policy,
        })
    }
    /// Only real SMS jobs. A confirmed destination wins over other failures.
    /// The caller already has a locally visible UUID. No payload leaves the queue.
    pub fn confirmed_sms_id(&self, c: &Claim) -> Result<Option<String>> {
        Ok(self.conn.query_row(&format!("SELECT message_id FROM jobs j WHERE j.id=? AND j.attempt_id=? AND j.state='confirmed' AND j.purpose='sms' AND NOT ({IS_NOTICE}) AND NOT EXISTS(SELECT 1 FROM receipt_call n WHERE n.seq=j.seq)"), params![c.id,c.attempt_id],|r|r.get(0)).optional()?)
    }
    pub fn sms_delivery_totals(&self, id: &str, epoch: u64) -> Result<Option<SmsDeliveryTotals>> {
        if Uuid::parse_str(id).is_err() || epoch == 0 || epoch > i64::MAX as u64 {
            return Err(Error::Invalid);
        }
        let mut statement=self.conn.prepare_cached(&format!(
            "SELECT count(*) FILTER(WHERE j.state='queued'),
              count(*) FILTER(WHERE j.state='in_flight'),
              count(*) FILTER(WHERE j.state='confirmed'),
              count(*) FILTER(WHERE j.state='failed'),
              count(*) FILTER(WHERE j.state='unknown'),
              count(*) FILTER(WHERE j.state='cancelled'),
              max(t.confirmed_at) FILTER(WHERE j.state='confirmed' AND t.confirmed_at BETWEEN 1 AND unixepoch()),
              min(d.recorded_at) FILTER(WHERE d.recorded_at BETWEEN 1 AND unixepoch()),
              max(t.requeued_at) FILTER(WHERE t.requeued_at BETWEEN 1 AND unixepoch()),
              CASE WHEN count(*)=1 THEN min(j.generation) END, min(j.target_id), min(j.rule_id)
             FROM jobs j LEFT JOIN receipt_timing t ON t.seq=j.seq
             LEFT JOIN receipt_display d ON d.seq=j.seq
             WHERE j.message_id=? AND j.line=? AND j.purpose='sms' AND COALESCE(d.hidden,0)=0 AND NOT ({IS_NOTICE})
             AND NOT EXISTS(SELECT 1 FROM receipt_call c WHERE c.seq=j.seq)
             HAVING count(*)>0"
        ))?;
        let row = statement
            .query_row(params![id, epoch as i64], |r| {
                Ok((
                    SmsDeliveryTotals {
                        queued: r.get(0)?,
                        in_flight: r.get(1)?,
                        confirmed: r.get(2)?,
                        failed: r.get(3)?,
                        unknown: r.get(4)?,
                        cancelled: r.get(5)?,
                        last_confirmed: r.get(6)?,
                        first_queued: r.get(7)?,
                        last_requeued: r.get(8)?,
                        ..Default::default()
                    },
                    r.get::<_, Option<i64>>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, String>(11)?,
                ))
            })
            .optional()?;
        let Some((mut totals, generation, target, rule)) = row else {
            return Ok(None);
        };
        // Never infer the provider of a mixed delivery or relabel history
        // from a newer policy that reuses the same target id.
        if let Some(generation) = generation {
            let meta = self.meta()?;
            if generation == meta.generation {
                let view = meta.policy.view();
                totals.channel = view
                    .targets
                    .iter()
                    .find(|item| item.id == target)
                    .map(|item| item.kind);
                totals.rule = view
                    .rules
                    .iter()
                    .position(|item| item.id == rule)
                    .map(|i| i + 1);
            }
        }
        Ok(Some(totals))
    }
    /// Private maintenance proof, independent of whether a log row is hidden.
    /// Use the newest successful channel. Never infer success from a read mark.
    pub fn sim_delivery_times(&self) -> Result<Vec<(String, i64, i64)>> {
        let mut stmt = self.conn.prepare_cached(&format!(
            "SELECT j.message_id,j.line,MAX(t.confirmed_at)
             FROM jobs j LEFT JOIN receipt_timing t ON t.seq=j.seq
             WHERE j.state='confirmed' AND j.purpose='sms' AND NOT ({IS_NOTICE})
               AND NOT EXISTS(SELECT 1 FROM receipt_call c WHERE c.seq=j.seq)
             GROUP BY j.message_id,j.line
             HAVING count(*)=count(t.confirmed_at) AND min(t.confirmed_at)>0
               AND max(t.confirmed_at)<=unixepoch()
             LIMIT ?"
        ))?;
        let rows = stmt
            .query_map([(MAX_RECEIPTS + 1) as i64], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if rows.len() > MAX_RECEIPTS
            || rows
                .iter()
                .any(|(id, line, _)| !model::uuid(id) || *line < 1)
        {
            return Err(Error::Storage);
        }
        Ok(rows)
    }
    pub fn sms_delivery(&self, id: &str) -> Result<(bool, bool)> {
        if Uuid::parse_str(id).is_err() {
            return Err(Error::Invalid);
        }
        Ok(self
            .conn
            .prepare_cached(&format!(
                "SELECT count(*) FILTER(WHERE j.state='confirmed')>0,
             count(*) FILTER(WHERE j.state IN ('queued','in_flight'))>0
             FROM jobs j WHERE j.message_id=? AND j.purpose='sms' AND NOT ({IS_NOTICE})
             AND NOT EXISTS(SELECT 1 FROM receipt_call c WHERE c.seq=j.seq)"
            ))?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }
    pub fn status(&self) -> Result<Status> {
        let m = self.meta()?;
        let count = |state: &str| -> Result<usize> {
            let count: i64 =
                self.conn
                    .query_row("SELECT count(*) FROM jobs WHERE state=?", [state], |r| {
                        r.get(0)
                    })?;
            usize::try_from(count).map_err(|_| Error::Storage)
        };
        let last_failure_reason: Option<String> = self
            .conn
            .query_row(
                "SELECT f.reason FROM jobs j JOIN receipt_failure f ON f.seq=j.seq \
                 WHERE j.state IN('failed','unknown','cancelled') ORDER BY j.seq DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        // Only report known times from this policy generation. A test probe
        // cannot establish real delivery. Compare queue age on the device.
        let oldest_pending_seconds = self.conn.query_row(
            "SELECT unixepoch()-min(coalesce(t.requeued_at,d.recorded_at))
             FROM jobs j LEFT JOIN receipt_display d ON d.seq=j.seq
             LEFT JOIN receipt_timing t ON t.seq=j.seq
             WHERE j.generation=? AND j.state IN ('queued','in_flight') AND j.purpose!='test'
             AND coalesce(t.requeued_at,d.recorded_at) BETWEEN 1 AND unixepoch()",
            [m.generation],
            |r| r.get(0),
        )?;
        let last_confirmed_at = self.conn.query_row(
            "SELECT max(t.confirmed_at) FROM receipt_timing t JOIN jobs j ON j.seq=t.seq
             WHERE j.generation=? AND j.state='confirmed' AND j.purpose!='test'
             AND t.confirmed_at BETWEEN 1 AND unixepoch()",
            [m.generation],
            |r| r.get(0),
        )?;
        let sms_today = self.conn.query_row(&format!(
            "SELECT (unixepoch()+28800)/86400, count(*) FILTER(WHERE j.state='confirmed'),
             count(*) FILTER(WHERE j.state='failed'),count(*) FILTER(WHERE j.state='unknown')
             FROM jobs j JOIN receipt_display d ON d.seq=j.seq
             WHERE j.purpose='sms' AND NOT ({IS_NOTICE}) AND j.generation=?
             AND NOT EXISTS(SELECT 1 FROM receipt_call c WHERE c.seq=j.seq)
             AND d.recorded_at BETWEEN (unixepoch()+28800)/86400*86400-28800 AND unixepoch()"),
            [m.generation],|r|Ok(serde_json::json!({"day":r.get::<_,i64>(0)?,
                "confirmed":r.get::<_,i64>(1)?,"failed":r.get::<_,i64>(2)?,"unknown":r.get::<_,i64>(3)?})))?;
        Ok(Status {
            sms_today,
            oldest_pending_seconds,
            last_confirmed_at,
            enabled: m.enabled,
            generation: m.generation as u64,
            queued: count("queued")?,
            in_flight: count("in_flight")?,
            unknown: count("unknown")?,
            failed: count("failed")?,
            last_failure_reason: log::parse_failure(last_failure_reason),
            process_state_verified: false,
        })
    }
    pub fn policy_view(&self) -> Result<PolicyView> {
        let meta = self.meta()?;
        let mut view = meta.policy.view();
        view.enabled = meta.enabled;
        Ok(view)
    }
    /// A dead worker can leave only a claim, or an event not yet captured.
    /// Inspect the same cursors as capture() without reading message contents.
    pub fn has_pending_work(&self, reader: &rustsimhub_storage::Handle) -> Result<bool> {
        let m = self.meta()?;
        if !m.enabled {
            return Ok(false);
        }
        let pending: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE state IN ('queued','in_flight'))",
            [],
            |r| r.get(0),
        )?;
        if pending {
            return Ok(true);
        }
        if m.policy.rules.iter().any(|r| r.share.is_call()) {
            let head = reader
                .call_notification_head()
                .map_err(|_| Error::Storage)?;
            if cursor(&head, &self.binding.realm)? > self.call_cursor(m.generation)? {
                return Ok(true);
            }
            if m.policy.rules.iter().all(|r| r.share.is_call()) {
                return Ok(false);
            }
        }
        let head = reader.inbox_event_head().map_err(|_| Error::Storage)?;
        Ok(cursor(&head, &self.binding.realm)? > m.seq)
    }
    fn owned_policy(&self) -> Result<Policy> {
        let meta = self.meta()?;
        let bytes = zeroize::Zeroizing::new(serde_json::to_vec(meta.policy.as_ref())?);
        let mut policy: Policy = serde_json::from_slice(&bytes)?;
        policy.enabled = meta.enabled;
        Ok(policy)
    }
    pub fn resolve_policy_edit(&self, binding: &Binding, edit: PolicyEdit) -> Result<Policy> {
        self.require_binding(binding)?;
        edit.resolve(self.owned_policy()?)
    }
    /// Bounded request history. Absence may also mean pruning or recovery;
    /// it is deliberately not a proof that a mutation never happened.
    pub fn configuration_receipt(
        &self,
        binding: &Binding,
        request_id: &str,
    ) -> Result<Option<u64>> {
        self.require_binding(binding)?;
        if !crate::model::uuid(request_id) {
            return Err(Error::Invalid);
        }
        let generation: Option<i64> = self
            .conn
            .query_row(
                "SELECT generation FROM requests WHERE id=?",
                [request_id],
                |row| row.get(0),
            )
            .optional()?;
        generation
            .map(|n| {
                u64::try_from(n)
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or(Error::Storage)
            })
            .transpose()
    }
    pub(crate) fn policy_with_enabled(&self, enabled: bool) -> Result<Policy> {
        let mut policy = self.owned_policy()?;
        policy.enabled = enabled;
        policy.validate()?;
        Ok(policy)
    }
    /// Caller authenticates and rechecks the actual recent Owner. Start/change
    /// uses the REAL committed business event head, never a caller's old cursor.
    pub fn configure(
        &mut self,
        binding: &Binding,
        expected: u64,
        request_id: &str,
        policy: Policy,
        head: InboxCursor,
    ) -> Result<u64> {
        self.configure_heads(binding, expected, request_id, policy, (head, None))
    }

    pub(crate) fn configure_heads(
        &mut self,
        binding: &Binding,
        expected: u64,
        request_id: &str,
        policy: Policy,
        (head, call_head): (InboxCursor, Option<InboxCursor>),
    ) -> Result<u64> {
        if self.probe.is_some() {
            return Err(Error::Busy);
        }
        binding.validate()?;
        policy.validate()?;
        if binding != &self.binding || !crate::model::uuid(request_id) {
            return Err(Error::Forbidden);
        }
        let seq = cursor(&head, &binding.realm)?;
        let call_seq = call_head
            .as_ref()
            .map(|h| cursor(h, &binding.realm))
            .transpose()?;
        if call_seq.is_some() != (policy.enabled && policy.rules.iter().any(|r| r.share.is_call()))
        {
            return Err(Error::Invalid);
        }
        let encoded = zeroize::Zeroizing::new(serde_json::to_string(&policy)?);
        // Only client intent identifies a retry. The live business head may
        // advance between an applied request and a lost-response retry; it
        // must not turn that same request into a conflicting new operation.
        // The FIRST committed request still samples/persists the actual head.
        let intent =
            zeroize::Zeroizing::new(serde_json::to_vec(&(binding, expected, encoded.as_str()))?);
        let digest = Sha256::digest(&*intent);
        let old = self
            .conn
            .query_row(
                "SELECT digest,generation FROM requests WHERE id=?",
                [request_id],
                |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()?;
        if let Some((saved, generation)) = old {
            if saved != digest.as_slice() {
                return Err(Error::Conflict);
            }
            if self.meta()?.generation != generation {
                return Err(Error::Stale);
            }
            return Ok(generation as u64);
        }
        if seq < self.fence(binding, expected)?.seq {
            return Err(Error::Stale);
        }
        let next = expected
            .checked_add(1)
            .filter(|n| *n <= i64::MAX as u64)
            .ok_or(Error::Full)?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE jobs SET state='cancelled',request=NULL WHERE state='queued'",
            [],
        )?;
        tx.execute(
            "UPDATE jobs SET state='unknown' WHERE state='in_flight'",
            [],
        )?;
        tx.execute(
            "UPDATE history_batches SET state='cancelled' WHERE state='prepared'",
            [],
        )?;
        tx.execute(
            "UPDATE meta SET generation=?,enabled=?,cursor=?,policy=? WHERE singleton=1",
            params![next as i64, policy.enabled, seq, encoded.as_str()],
        )?;
        tx.execute("DELETE FROM call_cursor", [])?;
        if let Some(head) = call_seq {
            tx.execute(
                "INSERT INTO call_cursor(singleton,generation,cursor) VALUES(1,?,?)",
                params![next as i64, head],
            )?;
        }
        tx.execute(
            "INSERT INTO requests(id,digest,generation) VALUES(?,?,?)",
            params![request_id, digest.as_slice(), next as i64],
        )?;
        // Expired request IDs cannot replay: their old expected generation no
        // longer matches. Keep a bounded 64-response idempotency window.
        tx.execute("DELETE FROM requests WHERE seq NOT IN(SELECT seq FROM requests ORDER BY seq DESC LIMIT 64)",[])?;
        tx.commit()?;
        // Drop cached old credentials/compiled filters on a committed change.
        self.policy_cache.get_mut().take();
        self.history_deadlines.clear();
        Ok(next)
    }
    pub fn event_cursor(&self) -> Result<InboxCursor> {
        let m = self.meta()?;
        Ok(InboxCursor {
            db_epoch: self.binding.realm.clone(),
            seq: m.seq.to_string(),
        })
    }
    /// Cursor advance and all recipients commit atomically. Backpressure leaves
    /// this cursor intact; no successfully queued message is silently dropped.
    pub fn ingest(
        &mut self,
        binding: &Binding,
        generation: u64,
        at: InboxCursor,
        message: Option<&Message>,
    ) -> Result<usize> {
        self.ingest_event(binding, generation, at, message, None)
    }
    fn ingest_event(
        &mut self,
        binding: &Binding,
        generation: u64,
        at: InboxCursor,
        message: Option<&Message>,
        call_kind: Option<Share>,
    ) -> Result<usize> {
        let m = self.fence(binding, generation)?;
        if !m.enabled {
            return Err(Error::Disabled);
        }
        if self.probe.is_some() {
            return Ok(0);
        }
        let previous = if call_kind.is_some() {
            self.call_cursor(m.generation)?
        } else {
            m.seq
        };
        let seq = cursor(&at, &binding.realm)?;
        if seq < previous {
            return Err(Error::Stale);
        }
        if seq == previous {
            return Ok(0);
        }
        let mut jobs = Vec::new();
        let mut recipients = std::collections::HashSet::new();
        if let Some(message) = message {
            message.validate()?;
            for rule in &m.policy.rules {
                if call_kind.map_or_else(|| rule.matches(message), |kind| kind == rule.share) {
                    for target_id in &rule.targets {
                        if !recipients.insert(target_id) {
                            continue;
                        }
                        let exists:bool=self.conn.query_row("SELECT EXISTS(SELECT 1 FROM jobs WHERE message_id=? AND target_id=? AND generation=?)",params![message.id,target_id,m.generation],|r|r.get(0))?;
                        if exists {
                            continue;
                        }
                        let target = m
                            .policy
                            .targets
                            .iter()
                            .find(|t| &t.id == target_id)
                            .ok_or(Error::Storage)?;
                        let id = Uuid::new_v4().to_string();
                        let delivery = if call_kind.is_some() {
                            model::prepare_call_notification(target, rule, message, &id)?
                        } else {
                            prepare(target, rule, message, &id)?
                        };
                        let request = zeroize::Zeroizing::new(serde_json::to_string(&delivery)?);
                        if request.len() > 65536 {
                            return Err(Error::Invalid);
                        }
                        jobs.push((id, target_id.clone(), rule.id.clone(), request));
                    }
                }
            }
        }
        let (pending, total): (i64, i64) = self.conn.query_row(
            "SELECT coalesce(sum(state IN('queued','in_flight','unknown')),0),count(*) FROM jobs",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let pending = usize::try_from(pending).map_err(|_| Error::Storage)?;
        let total = usize::try_from(total).map_err(|_| Error::Storage)?;
        if pending > MAX_PENDING
            || total > MAX_RECEIPTS
            || jobs.len() > MAX_PENDING - pending
            || jobs.len() > MAX_RECEIPTS - total
        {
            return Err(Error::Full);
        }
        let count = jobs.len();
        let tx = self.conn.transaction()?;
        for (id, target, rule, request) in jobs {
            let message = message.ok_or(Error::Storage)?;
            tx.execute("INSERT INTO jobs(id,message_id,target_id,rule_id,generation,line,state,request) VALUES(?,?,?,?,?,?,'queued',?)",params![id,message.id,target,rule,m.generation,message.line.0 as i64,request.as_str()])?;
            if let Some(kind) = call_kind {
                let name = serde_json::to_value(kind)?;
                tx.execute(
                    "INSERT INTO receipt_call(seq,kind) VALUES(?,?)",
                    params![tx.last_insert_rowid(), name.as_str().ok_or(Error::Invalid)?],
                )?;
            }
        }
        if call_kind.is_some() {
            if tx.execute(
                "UPDATE call_cursor SET cursor=? WHERE singleton=1 AND generation=? AND cursor=?",
                params![seq, m.generation, previous],
            )? != 1
            {
                return Err(Error::Stale);
            }
        } else {
            tx.execute("UPDATE meta SET cursor=? WHERE singleton=1", [seq])?;
        }
        tx.commit()?;
        Ok(count)
    }
    /// Use actual Store events/details, not a separately invented SMS feed.
    /// Called only while enabled by Core. No polling loop is started here.
    pub fn capture(
        &mut self,
        binding: &Binding,
        generation: u64,
        reader: &rustsimhub_storage::Handle,
    ) -> Result<usize> {
        let current = self.fence(binding, generation)?;
        if !current.enabled {
            return Err(Error::Disabled);
        }
        if self.probe.is_some() {
            // Do not even read business SMS while testing a push destination.
            return Ok(0);
        }
        let before = reader.line_status().map_err(|_| Error::Storage)?;
        if before.status != rustsimhub_storage::LineStatus::Ready {
            return Err(Error::Stale);
        }
        let count = if current.policy.rules.iter().any(|r| r.share.is_call()) {
            self.capture_calls(binding, generation, reader, before.line)?
        } else {
            0
        };
        if !current.policy.rules.is_empty()
            && current.policy.rules.iter().all(|r| r.share.is_call())
        {
            return Ok(count);
        }
        let page = reader
            .inbox_events(Some(self.event_cursor()?), 32)
            .map_err(|e| {
                if e == rustsimhub_storage::Error::ResyncRequired {
                    Error::Stale
                } else {
                    Error::Storage
                }
            })?;
        if page.cursor.db_epoch != binding.realm {
            return Err(Error::Stale);
        }
        let mut count = count;
        for event in page.events {
            let message = if event.kind == "sms_received" && event.line == before.line {
                let id = event.sms_id.ok_or(Error::Storage)?;
                match reader.forwarding_sms_detail(id.clone()) {
                    Ok((d, duplicate_candidate)) => {
                        if d.summary.id != id || d.summary.line != event.line {
                            return Err(Error::Stale);
                        }
                        Some(Message {
                            id: d.summary.id,
                            line: d.summary.line,
                            sender: d.sender,
                            timestamp: d.timestamp,
                            body: d.text,
                            duplicate_candidate,
                            binary: d.summary.binary,
                        })
                    }
                    Err(rustsimhub_storage::Error::NotFound) => None, // Local trash is never an alternate source.
                    Err(_) => return Err(Error::Storage),
                }
            } else {
                None
            };
            let live = reader.line_status().map_err(|_| Error::Storage)?;
            if live.status != rustsimhub_storage::LineStatus::Ready || live.line != before.line {
                return Err(Error::Stale);
            }
            count += self.ingest(
                binding,
                generation,
                InboxCursor {
                    db_epoch: binding.realm.clone(),
                    seq: event.seq,
                },
                message.as_ref(),
            )?;
        }
        Ok(count)
    }
    /// SINGLE application attempt. The eventual transport must recheck the
    /// live authority/line fence again immediately before application writes.
    pub fn claim(
        &mut self,
        binding: &Binding,
        generation: u64,
        live_line: LineEpoch,
    ) -> Result<Option<Claim>> {
        self.claim_with_live_line(binding, generation, || Ok(live_line))
    }
    /// Fence the switch/generation before asking the business store for a line.
    /// The deferred read also avoids a second policy decode or reservation when
    /// the SMS source is unavailable. No callback runs while forwarding is off.
    pub(crate) fn claim_with_live_line(
        &mut self,
        binding: &Binding,
        generation: u64,
        live_line: impl FnOnce() -> Result<LineEpoch>,
    ) -> Result<Option<Claim>> {
        let m = self.fence(binding, generation)?;
        if !m.enabled {
            return Err(Error::Disabled);
        }
        let live_line = live_line()?;
        if live_line.0 == 0 || live_line.0 > i64::MAX as u64 {
            return Err(Error::Invalid);
        }
        let probe_id = self.probe.as_ref().map(|p| p.id.as_str());
        let tx = self.conn.transaction()?;
        let active: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE state='in_flight' AND (?1 IS NULL OR id!=?1 OR attempt_id IS NOT NULL))",
            [probe_id],
            |r| r.get(0),
        )?;
        if active {
            return Err(Error::Busy);
        }
        tx.execute(
            "UPDATE jobs SET state='cancelled',request=NULL WHERE state='queued' AND line!=?",
            [live_line.0 as i64],
        )?;
        let row = tx
            .query_row(
                "SELECT id,generation,request FROM jobs WHERE (?1 IS NULL AND state='queued') OR (id=?1 AND state='in_flight' AND attempt_id IS NULL AND purpose='test' AND line=?2) ORDER BY seq LIMIT 1",
                params![probe_id, live_line.0 as i64],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        let result = if let Some((id, generation, request)) = row {
            if generation != m.generation || request.len() > 65536 {
                return Err(Error::Stale);
            }
            let request = zeroize::Zeroizing::new(request);
            let request: PreparedDelivery = serde_json::from_str(&request)?;
            #[cfg(feature = "smtp-production-candidate")]
            request.validate()?;
            let attempt_id = Uuid::new_v4().to_string();
            tx.execute(
                "UPDATE jobs SET state='in_flight',attempt_id=? WHERE id=? AND (state='queued' OR (state='in_flight' AND attempt_id IS NULL AND purpose='test'))",
                params![attempt_id, id],
            )?;
            Some(Claim {
                id,
                attempt_id,
                generation: generation as u64,
                line: live_line,
                request,
                #[cfg(feature = "smtp-production-candidate")]
                binding: self.binding.clone(),
            })
        } else {
            None
        };
        tx.commit()?;
        Ok(result)
    }
    /// Only the exact outstanding attempt can report a result. A late response
    /// after disable/restart remains Unknown rather than reviving an old job.
    pub fn finish(&mut self, binding: &Binding, claim: &Claim, state: State) -> Result<()> {
        self.finish_report(binding, claim, state, None)
    }

    pub fn finish_report(
        &mut self,
        binding: &Binding,
        claim: &Claim,
        state: State,
        failure_reason: Option<crate::Failure>,
    ) -> Result<()> {
        if ![State::Confirmed, State::Failed, State::Unknown].contains(&state)
            || (state == State::Confirmed && failure_reason.is_some())
        {
            return Err(Error::Invalid);
        }
        if !self.fence(binding, claim.generation)?.enabled {
            return Err(Error::Disabled);
        }
        let tx = self.conn.transaction()?;
        let seq: i64 = tx
            .query_row(
                "UPDATE jobs SET state=?1,request=CASE WHEN ?1='unknown' THEN request ELSE NULL END
             WHERE id=?2 AND attempt_id=?3 AND generation=?4 AND line=?5 AND state='in_flight'
             RETURNING seq",
                params![
                    state.name(),
                    claim.id,
                    claim.attempt_id,
                    claim.generation as i64,
                    claim.line.0 as i64
                ],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(Error::Stale)?;
        if state == State::Confirmed {
            tx.execute(
                "INSERT INTO receipt_timing(seq,confirmed_at)
                 SELECT seq,unixepoch() FROM jobs WHERE seq=? AND purpose!='test'
                 ON CONFLICT(seq) DO UPDATE SET confirmed_at=excluded.confirmed_at",
                [seq],
            )?;
        }
        if let Some(reason) = failure_reason {
            log::record_failure(&tx, seq, reason)?;
        }
        tx.commit()?;
        Ok(())
    }
    /// No content, credentials, URLs or bearer tickets in receipts.
    pub fn receipts(&self, after: i64, limit: usize) -> Result<Vec<Receipt>> {
        if after < 0 || !(1..=32).contains(&limit) {
            return Err(Error::Invalid);
        }
        self.read_receipts("WHERE j.seq>? ORDER BY j.seq LIMIT ?", after, limit)
    }

    /// Owner-run tests are left out: their result was shown when they ran.
    pub fn issues(&self) -> Result<Vec<Issue>> {
        let mut statement = self.conn.prepare(
            "SELECT g.line,g.state,g.n,g.seq,d.recorded_at,f.reason FROM
             (SELECT line,state,count(*) n,max(seq) seq FROM jobs
              WHERE state IN('failed','unknown') AND purpose!='test' GROUP BY line,state) g
             LEFT JOIN receipt_display d ON d.seq=g.seq
             LEFT JOIN receipt_failure f ON f.seq=g.seq ORDER BY g.seq DESC LIMIT 32",
        )?;
        let rows = statement.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<i64>>(4)?,
                log::parse_failure(r.get(5)?),
            ))
        })?;
        rows.map(|row| {
            let (line, state, count, seq, latest_at, reason) = row?;
            Ok(Issue {
                line: line as u64,
                state: if state == "failed" {
                    State::Failed
                } else {
                    State::Unknown
                },
                count: count as u64,
                latest_seq: seq.to_string(),
                latest_at: latest_at.filter(|at| *at > 0),
                reason,
            })
        })
        .collect()
    }
    pub fn recent_receipts(&self, before: Option<i64>, limit: usize) -> Result<Vec<Receipt>> {
        if before.is_some_and(|seq| seq <= 0) || !(1..=32).contains(&limit) {
            return Err(Error::Invalid);
        }
        self.read_receipts(
            "WHERE j.seq<=? ORDER BY j.seq DESC LIMIT ?",
            before.map_or(i64::MAX, |seq| seq - 1),
            limit,
        )
    }

    fn read_receipts(&self, window: &str, bound: i64, limit: usize) -> Result<Vec<Receipt>> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT j.seq,id,CASE WHEN {IS_NOTICE} THEN id ELSE message_id END,target_id,rule_id,generation,state,purpose='test',f.reason,(SELECT kind FROM receipt_call m WHERE m.seq=j.seq),({IS_NOTICE})
             FROM jobs j LEFT JOIN receipt_failure f ON f.seq=j.seq {window}"
        ))?;
        let rows = statement.query_map(params![bound, limit as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, bool>(7)?,
                log::parse_failure(r.get(8)?),
                r.get::<_, Option<String>>(9)?,
                r.get::<_, bool>(10)?,
            ))
        })?;
        rows.map(|row| {
            let (
                seq,
                id,
                message_id,
                target_id,
                rule_id,
                generation,
                state,
                synthetic,
                failure_reason,
                call_kind,
                notice,
            ) = row?;
            let generation = u64::try_from(generation)
                .ok()
                .filter(|n| *n > 0)
                .ok_or(Error::Storage)?;
            Ok(Receipt {
                seq: seq.to_string(),
                id,
                message_id,
                target_id,
                rule_id,
                generation,
                state: State::parse(&state)?,
                synthetic,
                failure_reason,
                call_kind,
                notice,
            })
        })
        .collect()
    }
    /// Explicit bounded housekeeping, to be exposed only behind recent Owner
    /// approval. Unknown/in-flight/queued receipts and payloads are never pruned.
    /// An acknowledged SMS may still be waiting for its durable read mark.
    /// While holding the sole writer lock, save these exact message IDs before
    /// removing their last evidence. A failed delete can safely retry the save.
    pub fn prune_terminal(
        &mut self,
        binding: &Binding,
        generation: u64,
        through: i64,
        save_reads: impl FnOnce(&[String]) -> Result<()>,
    ) -> Result<usize> {
        self.fence(binding, generation)?;
        if through < 0 {
            return Err(Error::Invalid);
        }
        // Submitted batches need every original job for owner archival.
        // A pending preview may also be bound to a failed job for in-place retry.
        const PRUNABLE: &str = "j.seq<=?1 AND j.state IN ('confirmed','failed','cancelled')
            AND NOT (j.purpose='test' AND j.generation=?2)
            AND j.id NOT IN (
                SELECT json_extract(d.value,'$.id') FROM history_batches b,
                json_each(b.plan,'$.preview.deliveries') d
                WHERE b.state IN ('prepared','submitted')
            )";
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let ids = tx
            .prepare(&format!(
                "SELECT DISTINCT j.message_id FROM jobs j
                 WHERE {PRUNABLE} AND j.state='confirmed' AND j.purpose='sms' AND NOT ({IS_NOTICE})
                 AND NOT EXISTS(SELECT 1 FROM receipt_call c WHERE c.seq=j.seq)
                 LIMIT ?3"
            ))?
            .query_map(
                params![through, generation as i64, (MAX_RECEIPTS + 1) as i64],
                |row| row.get(0),
            )?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        if ids.len() > MAX_RECEIPTS || ids.iter().any(|id| !model::uuid(id)) {
            return Err(Error::Storage);
        }
        if !ids.is_empty() {
            save_reads(&ids)?;
        }
        let pruned = tx.execute(
            &format!("DELETE FROM jobs AS j WHERE {PRUNABLE}"),
            params![through, generation as i64],
        )?;
        tx.commit()?;
        Ok(pruned)
    }
}

impl Queue {
    /// Current-generation test receipts remain until a new policy generation,
    /// including after explicit terminal pruning. This bounds replay history
    /// without allowing a pruned request to cause another provider write.
    pub fn enqueue_test(
        &mut self,
        binding: &Binding,
        generation: u64,
        request_id: &str,
        target_id: &str,
        line: LineEpoch,
    ) -> Result<Receipt> {
        let meta = self.fence(binding, generation)?;
        if !meta.enabled {
            return Err(Error::Disabled);
        }
        if self
            .probe
            .as_ref()
            .is_some_and(|p| p.id != request_id || p.target != target_id)
        {
            return Err(Error::Forbidden);
        }
        if !model::uuid(request_id) || !model::uuid(target_id) {
            return Err(Error::Invalid);
        }
        if let Some(receipt) = self.test_receipt(binding, request_id)? {
            if receipt.generation != generation || receipt.target_id != target_id {
                return Err(Error::Conflict);
            }
            return Ok(receipt);
        }
        let target = meta
            .policy
            .targets
            .iter()
            .find(|t| t.id == target_id)
            .ok_or(Error::Invalid)?;
        let request = zeroize::Zeroizing::new(serde_json::to_string(&prepare_test(
            target, request_id, line,
        )?)?);
        let (pending, total, tests): (i64, i64, i64) = self.conn.query_row(
            "SELECT coalesce(sum(state IN('queued','in_flight','unknown')),0),count(*),coalesce(sum(purpose='test' AND generation=?),0) FROM jobs",
            [generation as i64], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        if pending >= MAX_PENDING as i64 || total >= MAX_RECEIPTS as i64 || tests >= 64 {
            return Err(Error::Full);
        }
        // A caller controls the request UUID, never a business message UUID.
        // Keep synthetic message identities separate from any caller-chosen SMS.
        let message_id = Uuid::new_v4().to_string();
        // Temporary probes are durably reserved immediately. Even an older
        // compatible Core turns a crash/rollback into Unknown, never a queued
        // probe that might later escape when ordinary forwarding is enabled.
        let state = if self.probe.is_some() {
            "in_flight"
        } else {
            "queued"
        };
        self.conn.execute("INSERT INTO jobs(id,message_id,target_id,rule_id,generation,line,state,request,purpose) VALUES(?,?,?,?,?,?,?,?, 'test')",
            params![request_id,message_id,target_id,request_id,generation as i64,line.0 as i64,state,request.as_str()])?;
        self.test_receipt(binding, request_id)?
            .ok_or(Error::Storage)
    }
    pub fn notice_targets(&self, binding: &Binding) -> Result<(bool, Vec<(String, String)>)> {
        self.require_binding(binding)?;
        let meta = self.meta()?;
        let targets = meta
            .policy
            .view()
            .targets
            .into_iter()
            .map(|t| (t.id, t.kind.to_owned()))
            .collect();
        Ok((meta.enabled, targets))
    }
    /// Return only the state of the exact notice for this card, event and target.
    /// The private dedup key, request and other job types stay inside the queue.
    pub fn notice_state_current(
        &self,
        auth: &rustsimhub_auth::Auth,
        id: &str,
        target: &str,
        prefix: &str,
    ) -> Result<Option<State>> {
        self.binding.check_current(auth)?;
        if !model::uuid(id) || !model::uuid(target) || prefix.is_empty() {
            return Err(Error::Invalid);
        }
        let state: Option<String> = self
            .conn
            .query_row(
                &format!(
                    "SELECT j.state FROM jobs j WHERE j.id=?1 AND j.target_id=?2
                AND instr(j.message_id,?3)=1 AND {IS_NOTICE}"
                ),
                params![id, target, prefix],
                |row| row.get(0),
            )
            .optional()?;
        state.as_deref().map(State::parse).transpose()
    }
    /// Enqueue a deduplicated metadata-only notice (such as prepaid SIM activation
    /// reset or daily reminder) onto an existing forwarding target using the normal
    /// forwarding queue, receipts, and retry semantics without altering SMS/call rules.
    #[allow(clippy::too_many_arguments)]
    pub fn enqueue_notice(
        &mut self,
        binding: &Binding,
        request_id: &str,
        dedup_key: &str,
        target_id: &str,
        line: LineEpoch,
        title: &str,
        text: &str,
        event: &str,
    ) -> Result<Receipt> {
        self.require_binding(binding)?;
        let meta = self.meta()?;
        if !meta.enabled {
            return Err(Error::Disabled);
        }
        if !model::uuid(request_id)
            || !model::uuid(target_id)
            || model::uuid(dedup_key)
            || dedup_key.is_empty()
            || dedup_key.len() > 128
        {
            return Err(Error::Invalid);
        }
        if let Some(seq) = self
            .conn
            .query_row(
                "SELECT seq FROM jobs WHERE message_id=? AND target_id=? AND generation=?",
                params![dedup_key, target_id, meta.generation],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            return self
                .receipts(seq - 1, 1)?
                .into_iter()
                .next()
                .ok_or(Error::Storage);
        }
        let target = meta
            .policy
            .targets
            .iter()
            .find(|t| t.id == target_id)
            .ok_or(Error::Invalid)?;
        let request = zeroize::Zeroizing::new(serde_json::to_string(&model::prepare_notice(
            target, request_id, title, text, event, line,
        )?)?);
        let (pending, total): (i64, i64) = self.conn.query_row(
            "SELECT coalesce(sum(state IN('queued','in_flight','unknown')),0),count(*) FROM jobs",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if pending >= MAX_PENDING as i64 || total >= MAX_RECEIPTS as i64 {
            return Err(Error::Full);
        }
        self.conn.execute(
            "INSERT INTO jobs(id,message_id,target_id,rule_id,generation,line,state,request,purpose) VALUES(?,?,?,?,?,?,'queued',?,'sms')",
            params![
                request_id,
                dedup_key,
                target_id,
                NOTICE_RULE,
                meta.generation,
                line.0 as i64,
                request.as_str(),
            ],
        )?;
        let seq: i64 =
            self.conn
                .query_row("SELECT seq FROM jobs WHERE id=?", [request_id], |r| {
                    r.get(0)
                })?;
        self.receipts(seq - 1, 1)?
            .into_iter()
            .next()
            .ok_or(Error::Storage)
    }
    /// Only queued notice jobs are eligible; never recall an in-flight delivery.
    pub fn cancel_queued_notices(&mut self, binding: &Binding, prefix: &str) -> Result<usize> {
        self.cancel_notice_prefixes(binding, prefix, None)
    }
    pub(crate) fn cancel_notice_prefixes(
        &mut self,
        binding: &Binding,
        prefix: &str,
        other: Option<&str>,
    ) -> Result<usize> {
        self.require_binding(binding)?;
        for p in [Some(prefix), other].into_iter().flatten() {
            if p.is_empty() || p.len() > 96 || p.contains(['%', '_']) {
                return Err(Error::Invalid);
            }
        }
        // One statement so a failed reset cancellation also rolls back daily cancellation.
        let changed = self.conn.execute(
            &format!("UPDATE jobs AS j SET state='cancelled',request=NULL WHERE state='queued' AND {IS_NOTICE} AND (instr(j.message_id,?1)=1 OR instr(j.message_id,?2)=1)"),
            [Some(prefix), other],
        )?;
        Ok(changed)
    }
    pub fn test_receipt(&self, binding: &Binding, request_id: &str) -> Result<Option<Receipt>> {
        self.require_binding(binding)?;
        if !model::uuid(request_id) {
            return Err(Error::Invalid);
        }
        let seq: Option<i64> = self
            .conn
            .query_row(
                "SELECT seq FROM jobs WHERE id=? AND purpose='test'",
                [request_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(seq) = seq else {
            return Ok(None);
        };
        self.receipts(seq - 1, 1)?
            .into_iter()
            .next()
            .map(Some)
            .ok_or(Error::Storage)
    }
}

impl Queue {
    /// Internal Core admission after a recent Owner and live SIM check. The
    /// window is process-local, fixed at 45 seconds and cannot renew itself.
    /// It does not persistently enable forwarding or edit a saved policy.
    pub fn begin_probe(
        &mut self,
        binding: &Binding,
        generation: u64,
        id: &str,
        target: &str,
    ) -> Result<()> {
        let meta = self.fence(binding, generation)?;
        if self.probe.is_some() || meta.enabled {
            return Err(Error::Busy);
        }
        if !model::uuid(id)
            || !model::uuid(target)
            || !meta.policy.targets.iter().any(|t| t.id == target)
        {
            return Err(Error::Invalid);
        }
        if self.test_receipt(binding, id)?.is_some() {
            return Err(Error::Conflict);
        }
        let pending: i64 = self.conn.query_row(
            "SELECT count(*) FROM jobs WHERE state IN('queued','in_flight','unknown')",
            [],
            |r| r.get(0),
        )?;
        if pending != 0 {
            return Err(Error::Busy);
        }
        self.probe = Some(Probe {
            id: id.into(),
            target: target.into(),
            deadline: Instant::now() + Duration::from_secs(45),
        });
        Ok(())
    }
    pub fn probe_active(&self) -> bool {
        self.probe.is_some()
    }
    /// Exact-session cleanup; never revives or retries an ambiguous attempt.
    pub fn end_probe(&mut self, id: &str) -> Result<bool> {
        if !self.probe.as_ref().is_some_and(|p| p.id == id) {
            return Ok(false);
        }
        // Revocation does not depend on a successful disk write. If receipt
        // cleanup fails, all subsequent worker fences still fail closed.
        self.probe.as_mut().ok_or(Error::Stale)?.deadline = Instant::now();
        let tx = self.conn.transaction()?;
        tx.execute("UPDATE jobs SET state='cancelled',request=NULL WHERE id=? AND purpose='test' AND (state='queued' OR (state='in_flight' AND attempt_id IS NULL))", [id])?;
        tx.execute(
            "UPDATE jobs SET state='unknown' WHERE id=? AND purpose='test' AND state='in_flight'",
            [id],
        )?;
        tx.commit()?;
        self.probe = None;
        Ok(true)
    }
}

/// Targets and rules only, for an offline device backup. Messages, jobs and
/// receipts stay out, so nothing can be sent a second time from a copy.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    binding: Binding,
    policy: Policy,
}
/// Reads a stopped device. `None` means forwarding was never configured.
pub fn export_configuration(
    directory: &Path,
) -> Result<Option<(Binding, zeroize::Zeroizing<Vec<u8>>)>> {
    match fs::symlink_metadata(directory) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(m)
            if m.is_dir()
                && m.uid() == rustix::process::geteuid().as_raw()
                && m.mode() & 0o777 == 0o700 => {}
        _ => return Err(Error::Forbidden),
    }
    let path = directory.join("outbox.sqlite3");
    if !path.try_exists()? {
        return Ok(None);
    }
    let lock = file(&directory.join(".writer.lock"))?;
    lock.try_lock_exclusive().map_err(|_| Error::Busy)?;
    let _lock = WriterLock(lock);
    file(&path)?;
    let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let app: i64 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
    if app != APP_ID || !(version == FORMAT || OUTBOX_MIGRATION_FORMATS.contains(&version)) {
        return Err(Error::Forbidden);
    }
    let (binding, policy): (String, String) = conn.query_row(
        "SELECT binding,policy FROM meta WHERE singleton=1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let policy = zeroize::Zeroizing::new(policy);
    if binding.len() > 4096 || policy.len() > 65536 {
        return Err(Error::Storage);
    }
    let saved = Saved {
        binding: serde_json::from_str(&binding)?,
        policy: serde_json::from_str(&policy)?,
    };
    saved.binding.validate()?;
    saved.policy.validate()?;
    let bytes = zeroize::Zeroizing::new(serde_json::to_vec(&saved)?);
    Ok(Some((saved.binding, bytes)))
}
/// Checks and names the binding an exported configuration was made for.
pub fn exported_binding(bytes: &[u8]) -> Result<Binding> {
    let saved: Saved = serde_json::from_slice(bytes)?;
    saved.binding.validate()?;
    saved.policy.validate()?;
    Ok(saved.binding)
}
/// Writes an exported configuration for a restored device, always switched off:
/// the owner looks at the targets and turns it on again.
pub fn import_configuration(
    directory: &Path,
    bytes: &[u8],
    binding: Binding,
    head: InboxCursor,
) -> Result<()> {
    let saved: Saved = serde_json::from_slice(bytes)?;
    if saved.binding.device_key != binding.device_key
        || saved.binding.owner_key != binding.owner_key
        || directory.join("outbox.sqlite3").try_exists()?
    {
        return Err(Error::Forbidden);
    }
    let mut policy = saved.policy;
    policy.enabled = false;
    let mut queue = Queue::open(directory, binding.clone())?;
    let request = uuid::Uuid::new_v4().to_string();
    queue.configure_heads(&binding, 0, &request, policy, (head, None))?;
    Ok(())
}

#[cfg(test)]
mod tests;
