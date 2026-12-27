// SPDX-License-Identifier: AGPL-3.0-only
//! Core publishes expiring, content-free hints. It never opens GPIO/sysfs.
use rustsimhub_auth::{Auth, Error};
use rustsimhub_policy::Scope;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
const INPUT: &str = "/run/rustsimhub-led-input";
const ACTIVE_SERVICE: &str = "/run/rustsimhub-status-led/active.json";
const LEDGER: &str = "/var/lib/rustsimhub-core/state/indicator-read.json";
#[cfg(test)]
#[path = "status_led_flow_tests.rs"]
mod flow_tests;
#[cfg(test)]
#[path = "status_led_input_tests.rs"]
mod input_boundary_tests;
type Result<T> = std::result::Result<T, Error>;
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    sms: BTreeSet<String>,
    calls: BTreeSet<String>,
    connected: BTreeSet<String>,
}
#[derive(Default)]
struct State {
    views: HashMap<(String, String), Instant>,
    ledger: Option<Ledger>,
    waiting: HashMap<String, Instant>,
    pending: BTreeSet<String>,
    receipt_offset: usize,
    forward: Option<crate::forwarding::Controller>,
    sms_agent: String,
    sms_index: HashMap<String, String>,
    dirty: bool,
    snapshot: Option<Arc<rustsimhub_storage::IndicatorSnapshot>>,
    version: Option<(i64, i64, i64, i64)>,
}
static STATE: OnceLock<Mutex<State>> = OnceLock::new();
fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}
fn directory(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path).map_err(|_| Error::Io)?;
    if !m.is_dir() || m.uid() != rustix::process::geteuid().as_raw() || m.mode() & 0o777 != 0o700 {
        return Err(Error::Forbidden);
    }
    Ok(())
}
/// The LED runs as root without capabilities, so it reads through group root:
/// setgid 2750 owned by Core. A legacy 0700 directory still publishes, unread.
fn input_directory(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path).map_err(|_| Error::Io)?;
    let shared = m.mode() & 0o7777 == 0o2750 && m.gid() == 0;
    if !m.is_dir()
        || m.uid() != rustix::process::geteuid().as_raw()
        || !(shared || m.mode() & 0o7777 == 0o700)
    {
        return Err(Error::Forbidden);
    }
    Ok(())
}
fn enabled() -> bool {
    input_directory(Path::new(INPUT)).is_ok()
}
fn checked_read(path: &Path) -> Result<Vec<u8>> {
    checked_read_mode(path, &[0o600])
}
fn checked_read_mode(path: &Path, modes: &[u32]) -> Result<Vec<u8>> {
    let f = OpenOptions::new()
        .read(true)
        // A corrupt/non-regular ledger must not block Core before validation.
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
        .map_err(|_| Error::Io)?;
    let m = f.metadata().map_err(|_| Error::Io)?;
    if !m.is_file()
        || m.uid() != rustix::process::geteuid().as_raw()
        || !modes.contains(&(m.mode() & 0o7777))
        || m.nlink() != 1
        || m.len() > 4_194_304
    {
        return Err(Error::Forbidden);
    }
    let mut bytes = Vec::new();
    f.take(4_194_305)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Io)?;
    if bytes.len() > 4_194_304 {
        return Err(Error::InvalidInput);
    }
    Ok(bytes)
}
fn atomic(path: &Path, bytes: &[u8], persistent: bool) -> Result<()> {
    let parent = path.parent().ok_or(Error::Io)?;
    // Persistent ledger stays private; the runtime hint is group-readable.
    let mode = if persistent {
        directory(parent)?;
        0o600
    } else {
        input_directory(parent)?;
        0o640
    };
    match fs::symlink_metadata(path) {
        Ok(_) => {
            // A hint left by an older Core (0600) is replaced, not trusted.
            checked_read_mode(path, &[mode, 0o600])?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(Error::Io),
    }
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| Error::Io)?;
    let name: String = nonce.iter().map(|v| format!("{v:02x}")).collect();
    let temp = parent.join(format!(".indicator-{name}.pending"));
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(mode)
        .open(&temp)
        .map_err(|_| Error::Io)?;
    let written = (|| {
        f.set_permissions(fs::Permissions::from_mode(mode))
            .map_err(|_| Error::Io)?;
        f.write_all(bytes).map_err(|_| Error::Io)?;
        if persistent {
            f.sync_all().map_err(|_| Error::Io)?;
        }
        fs::rename(&temp, path).map_err(|_| Error::Io)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written?;
    if persistent {
        fs::File::open(parent)
            .and_then(|f| f.sync_all())
            .map_err(|_| Error::Io)?;
    }
    Ok(())
}
fn valid_id(value: &str) -> bool {
    value.len() == 36 && value.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}
fn validate(ledger: &Ledger) -> Result<()> {
    if [&ledger.sms, &ledger.calls, &ledger.connected]
        .iter()
        .any(|set| set.len() > 32768 || set.iter().any(|id| !valid_id(id)))
    {
        return Err(Error::InvalidInput);
    }
    Ok(())
}
fn load(
    s: &mut State,
    snapshot: &rustsimhub_storage::IndicatorSnapshot,
    path: &Path,
) -> Result<()> {
    if s.ledger.is_some() {
        return Ok(());
    }
    let ledger = match fs::symlink_metadata(path) {
        Ok(_) => {
            let value: Ledger =
                serde_json::from_slice(&checked_read(path)?).map_err(|_| Error::InvalidInput)?;
            validate(&value)?;
            value
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Adopt historical records as the baseline, once only.
            s.dirty = true;
            Ledger {
                sms: snapshot.sms.iter().cloned().collect(),
                calls: snapshot.calls.iter().map(|r| r.0.clone()).collect(),
                connected: BTreeSet::new(),
            }
        }
        Err(_) => return Err(Error::Io),
    };
    s.ledger = Some(ledger);
    Ok(())
}
fn flush(s: &mut State, path: &Path) -> Result<()> {
    if s.dirty {
        let ledger = s.ledger.as_ref().ok_or(Error::Io)?;
        validate(ledger)?;
        let bytes = serde_json::to_vec(ledger).map_err(|_| Error::Io)?;
        atomic(path, &bytes, true)?;
        s.dirty = false;
    }
    Ok(())
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceActive {
    expires_ms: u64,
    board: String,
}
fn uptime_ms() -> Result<u64> {
    let uptime = fs::read_to_string("/proc/uptime").map_err(|_| Error::Io)?;
    uptime
        .split('.')
        .next()
        .ok_or(Error::Io)?
        .parse::<u64>()
        .map_err(|_| Error::Io)?
        .checked_mul(1000)
        .ok_or(Error::Io)
}
fn service_active_at(path: &Path, now: u64) -> bool {
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
    else {
        return false;
    };
    let Ok(m) = file.metadata() else {
        return false;
    };
    if !m.is_file()
        || m.uid() != 0
        || m.gid() != 0
        || m.mode() & 0o7777 != 0o644
        || m.nlink() != 1
        || m.len() > 512
    {
        return false;
    }
    let mut bytes = Vec::new();
    if file.take(513).read_to_end(&mut bytes).is_err() || bytes.len() > 512 {
        return false;
    }
    let Ok(active) = serde_json::from_slice::<ServiceActive>(&bytes) else {
        return false;
    };
    matches!(active.board.as_str(), "thwc,ufi003" | "thwc,ufi001c")
        && active.expires_ms > now
        && active.expires_ms.saturating_sub(now) <= 30_000
}
fn service_active() -> bool {
    uptime_ms().is_ok_and(|now| service_active_at(Path::new(ACTIVE_SERVICE), now))
}
pub fn configuration(
    auth: &mut Auth,
    token: &str,
    view: String,
    active: bool,
) -> Result<serde_json::Value> {
    let p = auth.authorize(token, Scope::NetworkManage)?;
    if !valid_id(&view) || !enabled() {
        return Err(Error::Forbidden);
    }
    if active && !service_active() {
        return Ok(serde_json::json!({"ok":false,"available":false}));
    }
    let mut s = state().lock().map_err(|_| Error::Busy)?;
    let now = Instant::now();
    s.views.retain(|_, until| *until > now);
    let key = (p.id, view);
    if active {
        if s.views.len() >= 16 && !s.views.contains_key(&key) {
            return Err(Error::Busy);
        }
        s.views.insert(key, now + Duration::from_secs(25));
    } else {
        s.views.remove(&key);
    }
    Ok(serde_json::json!({"ok":true,"expires_in_seconds":25}))
}
pub(crate) fn sms_read_flags(messages: &[rustsimhub_storage::SmsSummary]) -> Option<Vec<bool>> {
    let state = state().lock().ok()?;
    let ledger = state.ledger.as_ref()?;
    Some(
        messages
            .iter()
            .map(|message| ledger.sms.contains(&message.id))
            .collect(),
    )
}
/// The caller supplies only confirmed inbox UUIDs, never call IDs or notice
/// keys. Persist one batch across all policy generations without looking up
/// numbers or attributing an old SIM's delivery to the current line.
pub(crate) fn persist_confirmed_sms(ids: &[String]) -> Result<()> {
    if !enabled() {
        return Err(Error::Busy);
    }
    persist_confirmed_sms_in(state(), Path::new(LEDGER), ids)
}

fn persist_confirmed_sms_in(state: &Mutex<State>, path: &Path, ids: &[String]) -> Result<()> {
    // The forwarding lock is held. Never wait here for the observer.
    let mut s = state.try_lock().map_err(|_| Error::Busy)?;
    let ledger = s.ledger.as_mut().ok_or(Error::Busy)?;
    let added: BTreeSet<_> = ids
        .iter()
        .filter(|id| !ledger.sms.contains(*id))
        .cloned()
        .collect();
    if ledger.sms.len() + added.len() > 32768 {
        return Err(Error::Busy);
    }
    ledger.sms.extend(added.iter().cloned());
    s.dirty |= !added.is_empty();
    // Even a previously observed mark may have failed its first flush.
    if let Err(error) = flush(&mut s, path) {
        let ledger = s.ledger.as_mut().ok_or(Error::Busy)?;
        for id in added {
            ledger.sms.remove(&id);
        }
        return Err(error);
    }
    Ok(())
}

pub fn read(id: &str, sms: bool) -> Result<()> {
    if !enabled() || !valid_id(id) {
        return Err(Error::Forbidden);
    }
    let mut s = state().lock().map_err(|_| Error::Busy)?;
    let added = {
        let ledger = s.ledger.as_mut().ok_or(Error::Busy)?;
        let set = if sms {
            &mut ledger.sms
        } else {
            &mut ledger.calls
        };
        if set.len() >= 32768 && !set.contains(id) {
            return Err(Error::Busy);
        }
        set.insert(id.to_owned())
    };
    s.dirty |= added;
    if let Err(error) = flush(&mut s, Path::new(LEDGER)) {
        if added {
            let ledger = s.ledger.as_mut().ok_or(Error::Busy)?;
            (if sms {
                &mut ledger.sms
            } else {
                &mut ledger.calls
            })
            .remove(id);
            s.dirty = true;
        }
        return Err(error);
    }
    Ok(())
}
pub fn connected(id: &str) {
    if !enabled() || !valid_id(id) {
        return;
    }
    let Ok(mut s) = state().lock() else {
        return;
    };
    if let Some(ledger) = s.ledger.as_mut() {
        if ledger.connected.len() < 32768 && ledger.connected.insert(id.to_owned()) {
            s.dirty = true;
        }
        let _ = flush(&mut s, Path::new(LEDGER));
    }
}
/// Record an actively rejected incoming call so it is never flagged as missed.
pub fn dismissed(id: &str) {
    if !enabled() || !valid_id(id) {
        return;
    }
    let Ok(mut s) = state().lock() else {
        return;
    };
    if let Some(ledger) = s.ledger.as_mut() {
        if ledger.calls.len() < 32768 && ledger.calls.insert(id.to_owned()) {
            s.dirty = true;
        }
        let _ = flush(&mut s, Path::new(LEDGER));
    }
}
fn indicators(
    ledger: &mut Ledger,
    snapshot: &rustsimhub_storage::IndicatorSnapshot,
) -> (bool, bool, bool) {
    let mut changed = false;
    for (id, _, phase) in &snapshot.calls {
        if *phase == 4 && ledger.connected.len() < 32768 {
            changed |= ledger.connected.insert(id.clone());
        }
    }
    let sms = snapshot.sms.iter().any(|id| !ledger.sms.contains(id));
    let calls = snapshot.calls.iter().any(|(id, direction, phase)| {
        *direction == 1
            && *phase == 7
            && !ledger.connected.contains(id)
            && !ledger.calls.contains(id)
    });
    (sms, calls, changed)
}
/// An incoming call that is ringing now (modem phase 3), for the LED flash.
fn ringing(snapshot: &rustsimhub_storage::IndicatorSnapshot) -> bool {
    snapshot
        .calls
        .iter()
        .any(|(_, direction, phase)| *direction == 1 && *phase == 3)
}
fn endpoint(agent: &str, id: &str) -> String {
    use sha2::{Digest, Sha256};
    format!(
        "rsh-message:{:x}",
        Sha256::digest(format!("{agent}\0{id}").as_bytes())
    )
}
fn read_batch(
    s: &mut State,
    agent: &str,
    epoch: u64,
    body: &serde_json::Value,
) -> Result<serde_json::Value> {
    let parse = |field: &str| -> Result<std::collections::BTreeMap<String, bool>> {
        let rows = body[field].as_object().ok_or(Error::InvalidInput)?;
        if rows.len() > 32 {
            return Err(Error::InvalidInput);
        }
        rows.iter()
            .map(|(k, v)| Ok((k.clone(), v.as_bool().ok_or(Error::InvalidInput)?)))
            .collect()
    };
    let sms = parse("sms")?;
    let calls = parse("calls")?;
    if epoch == 0 || s.version.map(|v| v.0 as u64) != Some(epoch) {
        return Err(Error::Busy);
    }
    let snap = s.snapshot.as_ref().ok_or(Error::Busy)?;
    let known = snap.sms.len() + snap.prior_sms.len();
    if !sms.is_empty() && (s.sms_agent != agent || s.sms_index.len() != known) {
        s.sms_index = snap
            .sms
            .iter()
            .chain(&snap.prior_sms)
            .map(|id| (endpoint(agent, id), id.clone()))
            .collect();
        s.sms_agent = agent.into();
    }
    let l = s.ledger.as_mut().ok_or(Error::Busy)?;
    let mut out = serde_json::json!({"epoch":epoch,"sms":{},"calls":{}});
    for (key, mark) in sms {
        if let Some(id) = s.sms_index.get(&key).filter(|id| valid_id(id)) {
            // The other client keeps the first record of a message that the
            // modem listed again after a cold boot. Either one being read counts.
            let read = mark
                || snap
                    .prior_sms_copies
                    .iter()
                    .any(|(older, newer)| older == id && l.sms.contains(newer));
            if read && l.sms.len() < 32768 {
                s.dirty |= l.sms.insert(id.clone());
            }
            if l.sms.contains(id) {
                out["sms"][&key] = true.into();
            }
        }
    }
    for (id, mark) in calls {
        if valid_id(&id)
            && !l.connected.contains(&id)
            && snap
                .calls
                .iter()
                .any(|(k, d, p)| k == &id && *d == 1 && *p == 7)
        {
            if mark && l.calls.len() < 32768 {
                s.dirty |= l.calls.insert(id.clone());
            }
            if l.calls.contains(&id) {
                out["calls"][&id] = true.into();
            }
        }
    }
    Ok(out)
}
// Use only opaque aliases already on this verified read-sync page. Do not
// add any local message ids or unrelated delivery/call records to the wire.
fn trace_page(s: &State, agent: &str, body: &serde_json::Value) -> Vec<(String, String)> {
    if body["include_delivery"] != true || s.sms_agent != agent {
        return Vec::new();
    }
    body["sms"]
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.keys())
        .take(32)
        .filter_map(|alias| {
            s.sms_index
                .get(alias)
                .filter(|id| valid_id(id))
                .map(|id| (alias.clone(), id.clone()))
        })
        .collect()
}
pub(crate) fn sync_read(
    auth: &Auth,
    agent: &str,
    epoch: u64,
    body: &serde_json::Value,
) -> Result<serde_json::Value> {
    let mut s = state().lock().map_err(|_| Error::Busy)?;
    let mut result = read_batch(&mut s, agent, epoch, body)?;
    flush(&mut s, Path::new(LEDGER))?;
    let page = trace_page(&s, agent, body);
    let forward = s.forward.clone();
    drop(s);
    if !page.is_empty() {
        if let Some(counts) = forward.and_then(|queue| queue.nas_delivery(auth, epoch, page)) {
            result["delivery"] = counts;
        }
    }
    Ok(result)
}

/// Return positive read receipts for missed calls on this page. Older clients
/// can ignore the additional field and continue querying explicit IDs.
pub(crate) fn missed_read_flags<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    let Ok(s) = state().lock() else {
        return Vec::new();
    };
    let Some(ledger) = s.ledger.as_ref() else {
        return Vec::new();
    };
    ids.filter(|id| ledger.calls.contains(*id))
        .map(str::to_owned)
        .collect()
}

/// Missed calls on the current line that keep the light on. `None` if the
/// ledger is not ready, which is not the same as no missed calls.
pub(crate) fn unread_missed() -> Option<BTreeSet<String>> {
    unread_missed_in(&*state().lock().ok()?)
}

fn unread_missed_in(s: &State) -> Option<BTreeSet<String>> {
    let (ledger, snapshot) = (s.ledger.as_ref()?, s.snapshot.as_ref()?);
    Some(
        snapshot
            .calls
            .iter()
            .filter(|(_, direction, phase)| *direction == 1 && *phase == 7)
            .map(|(id, ..)| id)
            .filter(|id| !ledger.connected.contains(*id) && !ledger.calls.contains(*id))
            .cloned()
            .collect(),
    )
}

pub(crate) fn annotate_missed(page: &mut serde_json::Value) {
    if let Ok(s) = state().lock() {
        annotate_missed_in(&s, page);
    }
}

fn annotate_missed_in(s: &State, page: &mut serde_json::Value) {
    let (Some(ledger), Some(snapshot), Some(rows)) =
        (&s.ledger, &s.snapshot, page["calls"].as_array_mut())
    else {
        return;
    };
    for row in rows {
        if let Some(id) = row["id"].as_str() {
            if snapshot
                .calls
                .iter()
                .any(|(key, direction, phase)| key == id && *direction == 1 && *phase == 7)
                && !ledger.connected.contains(id)
            {
                let read = ledger.calls.contains(id);
                row["missed"] = true.into();
                row["read"] = read.into();
            }
        }
    }
}

// Storage returns links in insertion order. Walk back to the oldest visible
// source, then forward to the rest of the group, including late copies.
fn share_sms_flags(flags: &mut BTreeSet<String>, links: &[(String, String)]) -> bool {
    let before = flags.len();
    for (older, newer) in links.iter().rev() {
        if flags.len() < 32768 && flags.contains(newer) && !flags.contains(older) && valid_id(older)
        {
            flags.insert(older.clone());
        }
    }
    for (older, newer) in links {
        if flags.len() < 32768 && flags.contains(older) && !flags.contains(newer) && valid_id(newer)
        {
            flags.insert(newer.clone());
        }
    }
    before != flags.len()
}

// Only accept an already persisted read mark as evidence across a modem
// restart. Never mark a past line read, or borrow a prior pending delivery.
fn inherit_prior_reads(s: &mut State, links: &[(String, String)]) -> Result<()> {
    let flags = &mut s.ledger.as_mut().ok_or(Error::Busy)?.sms;
    for (old, current) in links {
        if flags.len() < 32768 && flags.contains(old) && valid_id(current) {
            s.dirty |= flags.insert(current.clone());
        }
    }
    Ok(())
}

// Do not flash between ingestion and a normal delivery receipt. Never postpone
// an older failure because a different message arrived or was delivered.
fn reconcile_sms(
    s: &mut State,
    unread: &[String],
    links: &[(String, String)],
    receipts: Vec<(String, bool, bool)>,
    now: Instant,
) -> Result<bool> {
    let l = s.ledger.as_mut().ok_or(Error::Busy)?;
    for (id, ok, queued) in receipts {
        if ok && valid_id(&id) && l.sms.len() < 32768 {
            s.dirty |= l.sms.insert(id.clone());
        }
        if queued && !ok {
            s.pending.insert(id);
        } else {
            s.pending.remove(&id);
        }
    }
    s.dirty |= share_sms_flags(&mut l.sms, links);
    let mut pending = std::borrow::Cow::Borrowed(&s.pending);
    if !pending.is_empty() && !links.is_empty() {
        share_sms_flags(pending.to_mut(), links);
    }
    let mut next = HashMap::new();
    let mut alert = false;
    for id in unread.iter().filter(|id| !l.sms.contains(*id)) {
        let since = s.waiting.get(id).copied().unwrap_or(now);
        let grace = if pending.contains(id) { 90 } else { 15 };
        alert |= now.saturating_duration_since(since) >= Duration::from_secs(grace);
        next.insert(id.clone(), since);
    }
    s.pending.retain(|id| next.contains_key(id));
    s.waiting = next;
    Ok(alert)
}
#[derive(Serialize)]
struct Hint {
    expires_ms: u64,
    configuring: bool,
    unread_sms: bool,
    missed_calls: bool,
    ringing: bool,
}
impl Hint {
    fn idle(&self) -> bool {
        !(self.configuring || self.unread_sms || self.missed_calls || self.ringing)
    }
}

// Keep observing the store once per second. Only coalesce identical inactive
// runtime hints, and refresh well before the LED reader's ten-second expiry.
// Never coalesce a transition or trust the result of a failed publish.
fn publish_hint(
    mut hint: Hint,
    now: u64,
    last_idle: Option<u64>,
    write: impl FnOnce(&Hint) -> Result<()>,
) -> Result<Option<u64>> {
    let idle = hint.idle();
    if idle && last_idle.is_some_and(|at| now.checked_sub(at).is_some_and(|age| age < 4_000)) {
        return Ok(last_idle);
    }
    hint.expires_ms = now.saturating_add(10_000);
    write(&hint)?;
    Ok(idle.then_some(now))
}

fn publish(
    store: &rustsimhub_storage::Handle,
    forward: Option<&crate::forwarding::Controller>,
    last_idle: Option<u64>,
) -> Result<Option<u64>> {
    let receipts = |ids: &[String]| forward.map(|f| f.sms_receipts(ids)).unwrap_or_default();
    let hint = observe(state(), Path::new(LEDGER), store, receipts, Instant::now())?;
    publish_hint(hint, uptime_ms()?, last_idle, |hint| {
        let bytes = serde_json::to_vec(hint).map_err(|_| Error::Io)?;
        atomic(&Path::new(INPUT).join("state.json"), &bytes, false)
    })
}
fn observe(
    state: &Mutex<State>,
    ledger_path: &Path,
    store: &rustsimhub_storage::Handle,
    receipts: impl Fn(&[String]) -> Vec<(String, bool, bool)>,
    now: Instant,
) -> Result<Hint> {
    let version = store.indicator_version().map_err(|_| Error::Io)?;
    let mut s = state.lock().map_err(|_| Error::Busy)?;
    // The previous snapshot stays in place until the new one is complete, so a
    // read from a browser or NAS is never refused while receipts are queried.
    let snapshot = match &s.snapshot {
        Some(current) if s.version == Some(version) => current.clone(),
        _ => Arc::new(store.indicator_snapshot().map_err(|_| Error::Io)?),
    };
    load(&mut s, &snapshot, ledger_path)?;
    inherit_prior_reads(&mut s, &snapshot.prior_sms_copies)?;
    s.views.retain(|_, end| *end > now);
    let configuring = !s.views.is_empty();
    let ledger = s.ledger.as_ref().ok_or(Error::Io)?;
    let unread: Vec<_> = snapshot
        .sms
        .iter()
        .filter(|id| !ledger.sms.contains(*id))
        .cloned()
        .collect();
    let from = s.receipt_offset.min(unread.len().saturating_sub(1));
    let until = (from + 32).min(unread.len());
    s.receipt_offset = if until == unread.len() { 0 } else { until };
    // Never nest the indicator and forwarding locks. This publisher is single-writer.
    drop(s);
    let receipts = if unread.is_empty() {
        Vec::new()
    } else {
        receipts(&unread[from..until])
    };
    let mut s = state.lock().map_err(|_| Error::Busy)?;
    let sms = reconcile_sms(&mut s, &unread, &snapshot.sms_copies, receipts, now)?;
    let (_, calls, changed) = indicators(s.ledger.as_mut().ok_or(Error::Io)?, &snapshot);
    let ringing = ringing(&snapshot);
    s.dirty |= changed;
    flush(&mut s, ledger_path)?;
    if s.version != Some(version) {
        s.sms_index.clear();
    }
    s.snapshot = Some(snapshot);
    s.version = Some(version);
    Ok(Hint {
        expires_ms: 0,
        configuring,
        unread_sms: sms,
        missed_calls: calls,
        ringing,
    })
}
pub async fn run(
    store: rustsimhub_storage::Handle,
    forward: Option<crate::forwarding::Controller>,
) {
    if !enabled() {
        std::future::pending::<()>().await;
        return;
    }
    if let Ok(mut s) = state().lock() {
        s.forward = forward.clone();
    }
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_idle = None;
    loop {
        tick.tick().await;
        let h = store.clone();
        // Optional hints expire on failure; they cannot stop calls or messaging.
        last_idle = tokio::task::spawn_blocking({
            let forward = forward.clone();
            move || publish(&h, forward.as_ref(), last_idle)
        })
        .await
        .ok()
        .and_then(Result::ok)
        .flatten();
    }
}
pub async fn initialize(store: rustsimhub_storage::Handle) {
    if enabled() {
        let _ = tokio::task::spawn_blocking(move || publish(&store, None, None)).await;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_unchanged_idle_hints_are_coalesced() {
        let idle = || Hint {
            expires_ms: 0,
            configuring: false,
            unread_sms: false,
            missed_calls: false,
            ringing: false,
        };
        let mut last = None;
        let mut expiries = Vec::new();
        for now in (0..60_000).step_by(1_000) {
            last = publish_hint(idle(), now, last, |h| {
                expiries.push(h.expires_ms);
                Ok(())
            })
            .unwrap();
            assert!(expiries.last().unwrap() > &now);
        }
        assert_eq!(expiries.len(), 15);
        assert_eq!(expiries[0], 10_000);
        for alert in [
            Hint {
                ringing: true,
                ..idle()
            },
            Hint {
                configuring: true,
                ..idle()
            },
            Hint {
                unread_sms: true,
                ..idle()
            },
            Hint {
                missed_calls: true,
                ..idle()
            },
        ] {
            let active = publish_hint(alert, 57_000, last, |_| Ok(())).unwrap();
            assert_eq!(active, None);
            assert_eq!(
                publish_hint(idle(), 58_000, active, |_| Ok(())).unwrap(),
                Some(58_000)
            );
        }
        assert!(publish_hint(idle(), 60_000, last, |_| Err(Error::Io)).is_err());
        assert_eq!(
            publish_hint(idle(), 1_000, last, |_| Ok(())).unwrap(),
            Some(1_000)
        );
    }
    const SMS: &str = "11111111-1111-4111-8111-111111111111";
    const CALL: &str = "22222222-2222-4222-8222-222222222222";
    #[test]
    fn read_ack_and_answered_calls_do_not_create_missed_notifications() {
        let mut l = Ledger::default();
        let mut s = rustsimhub_storage::IndicatorSnapshot {
            sms: vec![SMS.into()],
            calls: vec![(CALL.into(), 1, 7)],
            ..Default::default()
        };
        assert_eq!(indicators(&mut l, &s), (true, true, false));
        l.sms.insert(SMS.into());
        assert_eq!(indicators(&mut l, &s), (false, true, false));
        s.calls[0].2 = 4;
        assert_eq!(indicators(&mut l, &s), (false, false, true));
        s.calls[0].2 = 7;
        assert_eq!(indicators(&mut l, &s), (false, false, false));
        l.connected.clear();
        l.calls.insert(CALL.into());
        assert_eq!(indicators(&mut l, &s), (false, false, false));
        s.calls[0].1 = 2;
        l.calls.clear();
        assert_eq!(indicators(&mut l, &s), (false, false, false));
    }
    #[test]
    fn delivery_is_per_sms_and_never_reads_a_call() {
        let now = Instant::now();
        let mut s = State {
            ledger: Some(Ledger::default()),
            ..Default::default()
        };
        let ids = vec![SMS.to_string(), CALL.to_string()];
        assert!(!reconcile_sms(&mut s, &ids, &[], vec![], now).unwrap());
        assert!(!reconcile_sms(
            &mut s,
            &ids,
            &[],
            vec![(SMS.into(), true, false), (CALL.into(), false, true)],
            now + Duration::from_secs(16)
        )
        .unwrap());
        assert!(reconcile_sms(
            &mut s,
            &ids,
            &[],
            vec![(CALL.into(), false, false)],
            now + Duration::from_secs(17)
        )
        .unwrap());
        let l = s.ledger.as_mut().unwrap();
        assert!(l.sms.contains(SMS) && !l.sms.contains(CALL) && l.calls.is_empty());
        l.sms.insert(CALL.into());
        assert!(!reconcile_sms(&mut s, &ids, &[], vec![], now + Duration::from_secs(91)).unwrap());
    }
    #[test]
    fn confirmed_or_manually_read_copies_are_quiet_but_failure_still_alerts() {
        let now = Instant::now();
        let third = "33333333-3333-4333-8333-333333333333";
        let ids = vec![SMS.to_owned(), CALL.to_owned(), third.to_owned()];
        let links = vec![(SMS.into(), CALL.into()), (CALL.into(), third.into())];
        let mut s = State {
            ledger: Some(Ledger::default()),
            ..Default::default()
        };
        let waiting = vec![(SMS.into(), false, true)];
        assert!(!reconcile_sms(&mut s, &ids, &links, waiting, now).unwrap());
        let later = now + Duration::from_secs(16);
        assert!(!reconcile_sms(&mut s, &ids, &links, vec![], later).unwrap());
        assert!(reconcile_sms(
            &mut s,
            &ids,
            &links,
            vec![(SMS.into(), false, false)],
            later
        )
        .unwrap());
        assert!(s.ledger.as_ref().unwrap().sms.is_empty());
        assert!(
            !reconcile_sms(&mut s, &ids, &links, vec![(SMS.into(), true, false)], later).unwrap()
        );
        assert_eq!(s.ledger.as_ref().unwrap().sms.len(), 3);
        assert!(s.dirty && s.waiting.is_empty());
        s.ledger = Some(Ledger::default());
        s.ledger.as_mut().unwrap().sms.insert(third.into());
        assert!(!reconcile_sms(&mut s, &ids, &links, vec![], later).unwrap());
        assert_eq!(s.ledger.as_ref().unwrap().sms.len(), 3);
        assert!(s.ledger.as_ref().unwrap().calls.is_empty());
    }
    #[test]
    fn reboot_copy_inherits_read_once_without_reverse_marks_or_pending_grace() {
        let late = "44444444-4444-4444-8444-444444444444";
        let links = [(SMS.into(), CALL.into())];
        let mut s = State {
            ledger: Some(Ledger::default()),
            ..Default::default()
        };
        s.pending.insert(SMS.into());
        let now = Instant::now();
        inherit_prior_reads(&mut s, &links).unwrap();
        let ids = [CALL.into(), late.into()];
        let current = [(CALL.into(), late.into())];
        assert!(!reconcile_sms(&mut s, &ids, &current, vec![], now).unwrap());
        assert!(reconcile_sms(
            &mut s,
            &ids,
            &current,
            vec![],
            now + Duration::from_secs(16)
        )
        .unwrap());
        s.ledger.as_mut().unwrap().sms.insert(CALL.into());
        inherit_prior_reads(&mut s, &links).unwrap();
        assert!(!s.ledger.as_ref().unwrap().sms.contains(SMS));
        s.ledger.as_mut().unwrap().sms = [SMS.into()].into();
        inherit_prior_reads(&mut s, &links).unwrap();
        assert!(s.dirty);
        assert!(!reconcile_sms(
            &mut s,
            &ids,
            &current,
            vec![],
            now + Duration::from_secs(17)
        )
        .unwrap());
        assert_eq!(s.ledger.as_ref().unwrap().sms.len(), 3);
        s.dirty = false;
        inherit_prior_reads(&mut s, &links).unwrap();
        assert!(!s.dirty);
    }
    #[test]
    fn nas_read_of_copy_reaches_original_and_late_copy_without_hiding_other_unread() {
        let other = "33333333-3333-4333-8333-333333333333";
        let late = "44444444-4444-4444-8444-444444444444";
        let mut s = State {
            ledger: Some(Ledger::default()),
            snapshot: Some(Arc::new(rustsimhub_storage::IndicatorSnapshot {
                sms: vec![SMS.into(), CALL.into(), other.into()],
                sms_copies: vec![(SMS.into(), CALL.into())],
                prior_sms_copies: vec![],
                prior_sms: vec![],
                calls: vec![(CALL.into(), 1, 7)],
            })),
            version: Some((4, 3, 1, 0)),
            ..Default::default()
        };
        let key = endpoint("nas", CALL);
        let mut q = serde_json::json!({"sms":{},"calls":{}});
        q["sms"][&key] = true.into();
        read_batch(&mut s, "nas", 4, &q).unwrap();
        let now = Instant::now();
        let mut snap = Arc::into_inner(s.snapshot.take().unwrap()).unwrap();
        assert!(!reconcile_sms(&mut s, &snap.sms, &snap.sms_copies, vec![], now).unwrap());
        snap.sms.push(late.into());
        snap.sms_copies.push((CALL.into(), late.into()));
        assert!(reconcile_sms(
            &mut s,
            &snap.sms,
            &snap.sms_copies,
            vec![],
            now + Duration::from_secs(16)
        )
        .unwrap());
        let ledger = s.ledger.as_mut().unwrap();
        assert!(ledger.sms.contains(SMS) && ledger.sms.contains(late));
        assert!(!ledger.sms.contains(other));
        assert_eq!(indicators(ledger, &snap), (true, true, false));
    }
    #[test]
    fn read_batch_requires_matching_device_line_and_missed_record() {
        let mut s = State {
            ledger: Some(Ledger::default()),
            snapshot: Some(Arc::new(rustsimhub_storage::IndicatorSnapshot {
                sms: vec![SMS.into()],
                calls: vec![(CALL.into(), 1, 3)],
                ..Default::default()
            })),
            version: Some((4, 1, 1, 0)),
            ..Default::default()
        };
        let key = endpoint("a", SMS);
        let mut q = serde_json::json!({"sms":{},"calls":{}});
        q["sms"][&key] = true.into();
        q["calls"][CALL] = true.into();
        assert!(read_batch(&mut s, "a", 5, &q).is_err());
        assert!(read_batch(&mut s, "b", 4, &q).unwrap()["sms"][&key].is_null());
        let result = read_batch(&mut s, "a", 4, &q).unwrap();
        assert_eq!(result["sms"][&key], true);
        assert!(trace_page(&s, "a", &q).is_empty());
        q["include_delivery"] = true.into();
        q["sms"]["unknown"] = true.into();
        assert!(trace_page(&s, "b", &q).is_empty());
        assert_eq!(
            trace_page(&s, "a", &q),
            vec![(key.clone(), SMS.to_string())]
        );
        assert!(result["calls"][CALL].is_null());
        Arc::get_mut(s.snapshot.as_mut().unwrap()).unwrap().calls[0].2 = 7;
        assert_eq!(read_batch(&mut s, "a", 4, &q).unwrap()["calls"][CALL], true);
        q["calls"][CALL] = false.into();
        assert_eq!(read_batch(&mut s, "a", 4, &q).unwrap()["calls"][CALL], true);
    }
    #[test]
    fn only_a_ringing_incoming_call_flashes() {
        let mut s = rustsimhub_storage::IndicatorSnapshot {
            sms: vec![],
            calls: vec![(CALL.into(), 1, 3)],
            ..Default::default()
        };
        assert!(ringing(&s));
        for (direction, phase) in [(2, 3), (1, 4), (1, 7), (2, 2)] {
            s.calls[0] = (CALL.into(), direction, phase);
            assert!(!ringing(&s));
        }
    }
    #[test]
    fn runtime_hint_is_group_readable_and_replaces_a_legacy_private_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input");
        fs::create_dir(&input).unwrap();
        fs::set_permissions(&input, fs::Permissions::from_mode(0o700)).unwrap();
        let path = input.join("state.json");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        atomic(&path, b"{}", false).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o7777, 0o640);
        assert_eq!(fs::read(&path).unwrap(), b"{}");
        // Wrong mode on an existing hint or a world-accessible directory is refused.
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(atomic(&path, b"{}", false).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        fs::set_permissions(&input, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(atomic(&path, b"{}", false).is_err());
        assert!(input_directory(&input).is_err());
        // The persistent ledger keeps its private 0600 mode.
        let ledger = dir.path().join("ledger");
        fs::create_dir(&ledger).unwrap();
        fs::set_permissions(&ledger, fs::Permissions::from_mode(0o700)).unwrap();
        atomic(&ledger.join("l.json"), b"{}", true).unwrap();
        assert_eq!(
            fs::metadata(ledger.join("l.json")).unwrap().mode() & 0o7777,
            0o600
        );
    }
    #[test]
    fn ledger_round_trip_and_path_payload_rejection() {
        let mut l = Ledger::default();
        l.sms.insert(SMS.into());
        let copy: Ledger = serde_json::from_slice(&serde_json::to_vec(&l).unwrap()).unwrap();
        assert!(copy.sms.contains(SMS));
        assert!(validate(&copy).is_ok());
        l.connected.insert("/etc/passwd".into());
        assert!(validate(&l).is_err());
    }
}
