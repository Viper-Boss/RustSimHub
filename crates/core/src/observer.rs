// SPDX-License-Identifier: AGPL-3.0-only
//! Read-only reconciliation. No Send/Create/Delete/Enable/PIN methods exist here.
use rustsimhub_auth::SimFingerprinter;
use rustsimhub_domain::LineEpoch;
use rustsimhub_storage::{Handle, IncomingSms, LineObservation, LineStatus};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[cfg(test)]
pub(crate) mod checks;
pub(crate) mod gnss;
pub(crate) mod ims;
mod sources;
mod watch;
use sources::Sources;
#[derive(Default, Clone, serde::Serialize)]
pub(crate) struct Stats {
    #[serde(skip)]
    pub(crate) ims: ims::Cache,
    #[serde(skip)]
    boot: Milestones,
    pub subscriptions: bool,
    pub reconciliations: u64,
    pub signals: u64,
    pub reconnects: u64,
    pub identity_invalidations: u64,
    pub object_read_errors: u64,
    pub sms_list_failures: u64,
    pub sms_list_recoveries: u64,
    pub storage_errors: u64,
    #[serde(skip)]
    pub own_number: Option<(LineEpoch, String)>,
    #[serde(skip)]
    radio: Option<RadioSample>,
    #[serde(skip)]
    gnss_source: Option<gnss::Source>,
}
// First observations by this Core, measured against the boot clock. A fresh
// SIM generation cannot inherit the previous registration or IMS timestamp.
#[derive(Default, Clone)]
struct Milestones {
    line: Option<LineEpoch>,
    sim: Option<u64>,
    registered: Option<u64>,
}

impl Milestones {
    fn observe(&mut self, line: LineEpoch, registered: bool, uptime: Option<u64>) {
        if self.line != Some(line) {
            *self = Self {
                line: Some(line),
                ..Self::default()
            };
        }
        self.sim = self.sim.or(uptime);
        if registered {
            self.registered = self.registered.or(uptime);
        }
    }
}

impl Stats {
    pub(crate) fn boot_stages(&self, line: LineEpoch) -> Option<serde_json::Value> {
        if self.boot.line != Some(line) {
            return None;
        }
        Some(serde_json::json!({
            "sim":self.boot.sim, "registered":self.boot.registered,
            "ims":self.ims.first_registration(line)
        }))
    }

    pub(crate) fn radio(&self, line: LineEpoch) -> Option<&Radio> {
        self.radio_with_age(line).map(|(radio, _)| radio)
    }
    pub(crate) fn radio_with_age(&self, line: LineEpoch) -> Option<(&Radio, Duration)> {
        let sample = self.radio.as_ref()?;
        let age = sample.seen.elapsed();
        (sample.line == line
            && age < Duration::from_secs(15)
            && watch::valid(&sample.guard, sample.fence))
        .then_some((&*sample.value, age))
    }
}
#[cfg(test)]
#[test]
fn milestones_follow_identity_and_keep_first_sample() {
    let mut m = Milestones::default();
    m.observe(LineEpoch(1), false, Some(7));
    m.observe(LineEpoch(1), true, Some(31));
    m.observe(LineEpoch(1), true, Some(48));
    assert_eq!((m.sim, m.registered), (Some(7), Some(31)));
    m.observe(LineEpoch(2), false, Some(60));
    assert_eq!((m.sim, m.registered), (Some(60), None));
}

pub(crate) type Metrics = Arc<Mutex<Stats>>;
fn metric(m: &Metrics, f: impl FnOnce(&mut Stats)) {
    if let Ok(mut s) = m.lock() {
        f(&mut s);
    }
}
const SERVICE: &str = "org.freedesktop.ModemManager1";
const MODEM: &str = "org.freedesktop.ModemManager1.Modem";
const MODEM_3GPP: &str = "org.freedesktop.ModemManager1.Modem.Modem3gpp";
const MODEM_SIGNAL: &str = "org.freedesktop.ModemManager1.Modem.Signal";

#[derive(Default, serde::Serialize, PartialEq, Eq)]
pub(crate) struct Radio {
    #[serde(skip_serializing_if = "Option::is_none")]
    operator: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operator_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    signal_percent: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    signal_rsrp: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    registration: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    access_technologies: Vec<&'static str>,
}

impl Radio {
    pub(crate) fn registration(&self) -> Option<&'static str> {
        self.registration
    }

    pub(crate) fn technologies(&self) -> &[&'static str] {
        &self.access_technologies
    }

    pub(crate) fn signal_percent(&self) -> Option<u32> {
        self.signal_percent
    }

    pub(crate) fn signal_rsrp(&self) -> Option<i32> {
        self.signal_rsrp
    }

    fn from_modem(properties: &HashMap<String, OwnedValue>) -> Self {
        // MMModemAccessTechnology assigns bits in this order; ANY is a mask,
        // never a report that the modem is using every technology.
        const NAMES: [&str; 18] = [
            "pots",
            "gsm",
            "gsm-compact",
            "gprs",
            "edge",
            "umts",
            "hsdpa",
            "hsupa",
            "hspa",
            "hspa+",
            "1xrtt",
            "evdo0",
            "evdoa",
            "evdob",
            "lte",
            "5gnr",
            "lte-cat-m",
            "lte-nb-iot",
        ];
        let access_technologies = properties
            .get("AccessTechnologies")
            .and_then(|value| u32::try_from(value).ok())
            .filter(|mask| *mask != u32::MAX)
            .map(|mask| {
                NAMES
                    .into_iter()
                    .enumerate()
                    .filter_map(|(bit, name)| (mask & (1 << bit) != 0).then_some(name))
                    .collect()
            })
            .unwrap_or_default();
        let signal_percent = properties
            .get("SignalQuality")
            .and_then(|value| value.try_clone().ok())
            .and_then(|value| <(u32, bool)>::try_from(value).ok())
            .and_then(|(percent, recent)| (recent && percent <= 100).then_some(percent));
        Self {
            access_technologies,
            signal_percent,
            ..Self::default()
        }
    }

    fn set_3gpp(&mut self, properties: &HashMap<String, OwnedValue>) {
        let text = |key| {
            properties
                .get(key)
                .and_then(|value| <&str>::try_from(value).ok())
                .map(str::trim)
        };
        self.operator = text("OperatorName")
            .filter(|name| {
                !name.is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
            })
            .map(str::to_owned);
        self.operator_code = text("OperatorCode")
            .filter(|code| {
                (5..=6).contains(&code.len()) && code.bytes().all(|byte| byte.is_ascii_digit())
            })
            .map(str::to_owned);
        self.registration = match properties
            .get("RegistrationState")
            .and_then(|value| u32::try_from(value).ok())
        {
            Some(0) => Some("idle"),
            Some(1) => Some("home"),
            Some(2) => Some("searching"),
            Some(3) => Some("denied"),
            Some(5) => Some("roaming"),
            Some(6) => Some("home-sms-only"),
            Some(7) => Some("roaming-sms-only"),
            Some(8) => Some("emergency-only"),
            Some(9) => Some("home-csfb-not-preferred"),
            Some(10) => Some("roaming-csfb-not-preferred"),
            Some(11) => Some("attached-rlos"),
            _ => None,
        };
    }

    fn set_lte_signal(&mut self, properties: &HashMap<String, OwnedValue>) {
        // While LTE is reported by the live modem, use the separately polled
        // LTE measurement if the generic signal percentage has gone stale.
        if self.signal_percent.is_some() || !self.access_technologies.contains(&"lte") {
            return;
        }
        if !properties
            .get("Rate")
            .and_then(|value| u32::try_from(value).ok())
            .is_some_and(|rate| (1..=30).contains(&rate))
        {
            return;
        }
        self.signal_rsrp = properties
            .get("Lte")
            .and_then(|value| value.try_clone().ok())
            .and_then(|value| HashMap::<String, OwnedValue>::try_from(value).ok())
            .and_then(|lte| lte.get("rsrp").and_then(|value| f64::try_from(value).ok()))
            .filter(|rsrp| (-160.0..=-40.0).contains(rsrp))
            .map(|rsrp| rsrp.round() as i32);
    }
}

#[derive(Clone)]
struct RadioSample {
    line: LineEpoch,
    seen: Instant,
    guard: tokio::sync::watch::Receiver<watch::Notice>,
    fence: u64,
    value: Arc<Radio>,
}

async fn radio_properties(
    connection: &zbus::Connection,
    owner: String,
    path: OwnedObjectPath,
    interface: &str,
) -> zbus::Result<HashMap<String, OwnedValue>> {
    let proxy = zbus::fdo::PropertiesProxy::builder(connection)
        .destination(owner)?
        .path(path)?
        .build()
        .await?;
    Ok(proxy.get_all(interface.try_into()?).await?)
}
fn identity_readable(lock: u32, state: i32) -> bool {
    // MM treats PIN2/PUK2 as operational; never submit an unlock code for ordinary reads.
    matches!(lock, 1 | 3 | 5) && (3..=11).contains(&state)
}
#[zbus::proxy(interface = "org.freedesktop.ModemManager1.Sim")]
trait Sim {
    #[zbus(property)]
    fn sim_identifier(&self) -> zbus::Result<String>;
}
#[zbus::proxy(interface = "org.freedesktop.ModemManager1.Modem.Messaging")]
trait Messaging {
    fn list(&self) -> zbus::Result<Vec<OwnedObjectPath>>;
}
struct Snapshot {
    owner: String,
    modem: OwnedObjectPath,
    sim: OwnedObjectPath,
    iccid: Option<String>,
    own_number: Option<String>,
    radio: Radio,
    status: LineStatus,
    state: i32,
}
/// A volatile binding tied to this connection and continuously polled identity fence.
#[derive(Clone)]
pub(crate) struct Binding {
    pub connection: zbus::Connection,
    pub context: rustsimhub_storage::SendContext,
    iccid: String,
    sim: OwnedObjectPath,
    guard: tokio::sync::watch::Receiver<watch::Notice>,
    fence: u64,
    seen: Instant,
}
impl Binding {
    pub(crate) fn card_tag(&self) -> [u8; 32] {
        use sha2::Digest;
        sha2::Sha256::digest(self.iccid.as_bytes()).into()
    }
    pub fn valid(&self) -> bool {
        self.seen.elapsed() < Duration::from_secs(15) && watch::valid(&self.guard, self.fence)
    }
    pub fn revision(&self) -> u64 {
        self.guard.borrow().revision
    }
    pub fn object_valid(&self, path: &str, revision: u64) -> bool {
        self.valid() && watch::sms_valid(&self.guard, self.fence, revision, path)
    }
    pub fn call_valid(&self, path: &str, revision: u64) -> bool {
        let n = self.guard.borrow();
        self.valid()
            && n.reset_calls <= revision
            && !n
                .retired_calls
                .iter()
                .any(|(r, p)| *r > revision && p == path)
    }
    pub async fn fresh(&self) -> bool {
        if !self.valid() {
            return false;
        }
        let Ok(path) = OwnedObjectPath::try_from(self.context.modem.as_str()) else {
            return false;
        };
        matches!(tokio::time::timeout(Duration::from_secs(5), snapshot(&self.connection, Some(&path), false)).await,
            Ok(Ok(s)) if self.valid() && s.owner == self.context.owner && s.modem == path && s.sim == self.sim && s.iccid.as_deref() == Some(&self.iccid) && s.status == LineStatus::Observing && (8..=11).contains(&s.state))
    }
}
pub(crate) type Bindings = tokio::sync::watch::Sender<Option<Binding>>;
fn canonical_own_number(value: &str) -> Option<String> {
    let number = value.trim();
    let digits = number.strip_prefix('+').unwrap_or(number);
    ((3..=15).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| number.to_owned())
}
async fn snapshot(
    c: &zbus::Connection,
    cached_modem: Option<&OwnedObjectPath>,
    read_radio: bool,
) -> Result<Snapshot> {
    let bus = zbus::fdo::DBusProxy::new(c).await?;
    let owner = bus.get_name_owner(SERVICE.try_into()?).await?.to_string();
    let (path, p) = if let Some(path) = cached_modem {
        let proxy = zbus::fdo::PropertiesProxy::builder(c)
            .destination(owner.clone())?
            .path(path.clone())?
            .build()
            .await?;
        (path.clone(), proxy.get_all(MODEM.try_into()?).await?)
    } else {
        let objects =
            zbus::fdo::ObjectManagerProxy::new(c, owner.as_str(), "/org/freedesktop/ModemManager1")
                .await?
                .get_managed_objects()
                .await?;
        if objects.len() > sources::MAX_OBJECTS + 128 {
            return Err("object limit".into());
        }
        let mut modems = objects.into_iter().filter(|(_, v)| v.contains_key(MODEM));
        let (path, mut interfaces) = modems.next().ok_or("no modem")?;
        if modems.next().is_some() {
            return Err("ambiguous modem".into());
        }
        (
            path,
            interfaces
                .remove(MODEM)
                .ok_or("modem interface unavailable")?,
        )
    };
    let sim = OwnedObjectPath::try_from(
        p.get("Sim")
            .ok_or("SIM property unavailable")?
            .try_clone()?,
    )?;
    let lock = u32::try_from(p.get("UnlockRequired").ok_or("lock unavailable")?)?;
    let state = i32::try_from(p.get("State").ok_or("state unavailable")?)?;
    let (iccid, status) = if sim.as_str() == "/" {
        (None, LineStatus::Absent)
    } else if !identity_readable(lock, state) {
        (
            None,
            if matches!(lock, 2 | 4 | 6..=16) {
                LineStatus::Locked
            } else {
                LineStatus::Unavailable
            },
        )
    } else {
        let simproxy = SimProxy::builder(c)
            .destination(owner.clone())?
            .path(sim.clone())?
            .build()
            .await?;
        let iccid = rustsimhub_domain::canonical_sim_identifier(&simproxy.sim_identifier().await?)
            .ok_or("SIM identity unavailable")?;
        (Some(iccid), LineStatus::Observing)
    };
    if bus.get_name_owner(SERVICE.try_into()?).await?.as_str() != owner {
        return Err("backend changed".into());
    }
    let own_number = p
        .get("OwnNumbers")
        .and_then(|value| value.try_clone().ok())
        .and_then(|value| Vec::<String>::try_from(value).ok())
        .and_then(|numbers| {
            numbers
                .iter()
                .find_map(|number| canonical_own_number(number))
        });
    Ok(Snapshot {
        owner,
        modem: path.clone(),
        sim,
        iccid,
        own_number,
        radio: if read_radio {
            Radio::from_modem(&p)
        } else {
            Radio::default()
        },
        status,
        state,
    })
}
async fn read_message(
    c: &zbus::Connection,
    s: &Snapshot,
    path: &OwnedObjectPath,
    line: rustsimhub_domain::LineEpoch,
) -> Result<Option<IncomingSms>> {
    let props = zbus::fdo::PropertiesProxy::builder(c)
        .destination(s.owner.clone())?
        .path(path.clone())?
        .build()
        .await?;
    let p: HashMap<String, OwnedValue> = props
        .get_all("org.freedesktop.ModemManager1.Sms".try_into()?)
        .await?;
    decode_message(&p, path.to_string(), line)
}
pub(crate) fn decode_message(
    p: &HashMap<String, OwnedValue>,
    source: String,
    line: rustsimhub_domain::LineEpoch,
) -> Result<Option<IncomingSms>> {
    let state = u32::try_from(p.get("State").ok_or("missing SMS state")?)?;
    let kind = u32::try_from(p.get("PduType").ok_or("missing SMS kind")?)?;
    if state != 3 || !matches!(kind, 1 | 32) {
        return Ok(None);
    }
    let string = |name: &str, max: usize| -> Result<String> {
        let value = <&str>::try_from(p.get(name).ok_or("missing SMS property")?)?;
        if value.len() > max {
            return Err("SMS property limit".into());
        }
        Ok(value.to_owned())
    };
    let data = Vec::<u8>::try_from(p.get("Data").ok_or("missing SMS data")?.try_clone()?)?;
    let text = string("Text", 4096)?;
    if data.len() > 4096 || (!data.is_empty() && !text.is_empty()) {
        return Err("SMS payload limit".into());
    }
    Ok(Some(IncomingSms {
        line,
        source,
        sender: string("Number", 256)?,
        timestamp: string("Timestamp", 128)?,
        text,
        data,
    }))
}
#[derive(Default)]
struct Stable {
    candidate: Option<(String, [u8; 32], Instant)>,
}
impl Stable {
    fn observe(&mut self, backend: &str, key: Option<[u8; 32]>, now: Instant) -> bool {
        let Some(key) = key else {
            self.candidate = None;
            return false;
        };
        match &self.candidate {
            Some((b, k, since)) if b == backend && k == &key => {
                return now.duration_since(*since) >= Duration::from_secs(2);
            }
            _ => {}
        }
        self.candidate = Some((backend.to_owned(), key, now));
        false
    }
}
async fn invalidate(store: &Handle, backend: String, metrics: &Metrics) {
    metric(metrics, |stats| {
        stats.own_number = None;
        stats.ims.clear();
        stats.radio = None;
        stats.gnss_source = None;
    });
    let h = store.clone();
    if !matches!(
        tokio::task::spawn_blocking(move || h.observe_line(LineObservation {
            backend,
            fingerprint: None,
            status: LineStatus::Unavailable
        }))
        .await,
        Ok(Ok(_))
    ) {
        metric(metrics, |s| {
            s.storage_errors = s.storage_errors.saturating_add(1)
        });
    }
}
struct Context<'a> {
    owner: String,
    prefix: String,
    fingerprinter: &'a SimFingerprinter,
    store: &'a Handle,
    metrics: &'a Metrics,
    bindings: Option<&'a Bindings>,
}
async fn reconcile(
    c: &zbus::Connection,
    context: &Context<'_>,
    stable: &mut Stable,
    sources: &mut Sources,
    cached_modem: &mut Option<OwnedObjectPath>,
    guard: tokio::sync::watch::Receiver<watch::Notice>,
    (fence, revision): (u64, u64),
) -> Result<bool> {
    let owner = context.owner.as_str();
    let backend_prefix = context.prefix.as_str();
    let fingerprinter = context.fingerprinter;
    let store = context.store;
    let metrics = context.metrics;
    let before = snapshot(c, cached_modem.as_ref(), false).await?;
    if before.owner != owner {
        return Err("backend changed".into());
    }
    *cached_modem = Some(before.modem.clone());
    // Modem capabilities are independent of SIM readiness. Cache only the
    // observer's fenced endpoint, never location data or SIM information.
    metric(metrics, |stats| {
        stats.gnss_source = Some(gnss::Source::new(c, &before, guard.clone(), fence));
    });
    let backend = format!("{backend_prefix}:{}:{}", before.modem, before.sim);
    let key = before
        .iccid
        .as_deref()
        .map(|id| fingerprinter.fingerprint(id))
        .transpose()?;
    let previous = stable.candidate.as_ref().map(|(b, k, _)| (b.clone(), *k));
    let ready = stable.observe(&backend, key, Instant::now());
    if previous != stable.candidate.as_ref().map(|(b, k, _)| (b.clone(), *k)) {
        sources.reset();
    }
    let status = if ready {
        LineStatus::Ready
    } else {
        before.status
    };
    let h = store.clone();
    let observe_guard = guard.clone();
    let send_backend = backend.clone();
    let view = tokio::task::spawn_blocking(move || {
        h.observe_line_if(
            LineObservation {
                backend,
                fingerprint: key,
                status,
            },
            move || watch::valid(&observe_guard, fence),
        )
    })
    .await??;
    if !ready {
        metric(metrics, |stats| {
            stats.own_number = None;
            stats.ims.clear();
            stats.radio = None;
        });
        if let Some(b) = context.bindings {
            b.send_replace(None);
        }
        return Ok(false);
    }
    metric(metrics, |s| {
        if s.boot.line != Some(view.line) || s.boot.sim.is_none() {
            s.boot
                .observe(view.line, false, crate::device_health::uptime());
        }
    });
    // A transient failure of Messaging.List must not tear down a healthy
    // voice binding. Identity and storage errors still fail closed below.
    if sources.list_due() {
        let list = async {
            MessagingProxy::builder(c)
                .destination(owner.to_owned())?
                .path(before.modem.clone())?
                .build()
                .await?
                .list()
                .await
        };
        if let Ok(Ok(paths)) = tokio::time::timeout(Duration::from_secs(1), list).await {
            if sources.needs_restore() {
                let h = store.clone();
                let line = view.line;
                let known = paths.iter().map(|p| p.to_string()).collect();
                let snapshot =
                    tokio::task::spawn_blocking(move || h.saved_sources(line, known)).await??;
                sources.restore(snapshot)?;
            }
            let recovering = sources.retry_in(Instant::now()).is_some();
            sources.refresh(paths)?;
            if recovering {
                metric(metrics, |s| {
                    s.sms_list_recoveries = s.sms_list_recoveries.saturating_add(1)
                });
            }
        } else {
            sources.list_failed(Instant::now());
            metric(metrics, |s| {
                s.sms_list_failures = s.sms_list_failures.saturating_add(1)
            });
        }
    }
    let (paths, mut more) = sources.next_batch();
    let mut batch = Vec::new();
    // Do not consume the 15s binding TTL on a batch of stalled GetAlls.
    let started = Instant::now();
    for (index, path) in paths.iter().enumerate() {
        if index > 0 && started.elapsed() >= Duration::from_secs(2) {
            sources.resume_after(&paths[index - 1]);
            more = true;
            break;
        }
        match tokio::time::timeout(
            Duration::from_secs(1),
            read_message(c, &before, path, view.line),
        )
        .await
        {
            Ok(Ok(Some(mut sms))) => {
                if !watch::sms_valid(&guard, fence, revision, path.as_str()) {
                    continue;
                }
                sources.bind(&mut sms)?;
                batch.push((path.clone(), sms));
            }
            Ok(Ok(None)) => sources.incomplete(path.as_str()),
            _ => metric(metrics, |s| {
                s.object_read_errors = s.object_read_errors.saturating_add(1)
            }),
        }
    }
    let after = snapshot(c, Some(&before.modem), true).await?;
    if before.owner != after.owner
        || before.modem != after.modem
        || before.sim != after.sim
        || before.iccid != after.iccid
        || after.status != LineStatus::Observing
    {
        return Err("SIM changed during read".into());
    }
    let h = store.clone();
    let radio_guard = guard.clone();
    let radio_owner = after.owner.clone();
    let radio_modem = after.modem.clone();
    let mut radio = after.radio;
    let seen = Instant::now();
    metric(metrics, |stats| {
        stats.own_number = after.own_number.map(|number| (view.line, number));
    });
    if let (Some(publisher), Some(fingerprint), Some(iccid)) = (context.bindings, key, after.iccid)
    {
        publisher.send_replace(Some(Binding {
            connection: c.clone(),
            context: rustsimhub_storage::SendContext {
                line: view.line,
                backend: send_backend,
                owner: after.owner,
                modem: after.modem.to_string(),
                fingerprint,
            },
            iccid,
            sim: after.sim,
            guard: guard.clone(),
            fence,
            seen: Instant::now(),
        }));
    }
    let failures = tokio::task::spawn_blocking(move || {
        let mut failures = 0u64;
        for (path, sms) in batch {
            if !watch::valid(&guard, fence) {
                break;
            }
            let receive_guard = guard.clone();
            if h.receive_sms_if(sms, move || {
                watch::sms_valid(&receive_guard, fence, revision, path.as_str())
            })
            .is_err()
            {
                failures += 1;
            }
        }
        failures
    })
    .await?;
    metric(metrics, |s| {
        s.storage_errors = s.storage_errors.saturating_add(failures);
        s.reconciliations = s.reconciliations.saturating_add(1);
    });
    // Refresh optional radio fields after completing SMS reconciliation.
    // The short task is independent of the call and SMS observer deadlines.
    let radio_connection = c.clone();
    let radio_metrics = metrics.clone();
    tokio::spawn(async move {
        let (operator, signal) = tokio::join!(
            tokio::time::timeout(
                Duration::from_millis(150),
                radio_properties(
                    &radio_connection,
                    radio_owner.clone(),
                    radio_modem.clone(),
                    MODEM_3GPP
                ),
            ),
            async {
                if radio.signal_percent.is_none() && radio.access_technologies.contains(&"lte") {
                    tokio::time::timeout(
                        Duration::from_millis(150),
                        radio_properties(&radio_connection, radio_owner, radio_modem, MODEM_SIGNAL),
                    )
                    .await
                    .ok()
                    .and_then(std::result::Result::ok)
                } else {
                    None
                }
            }
        );
        if let Ok(Ok(properties)) = operator {
            radio.set_3gpp(&properties);
        }
        if let Some(properties) = signal {
            radio.set_lte_signal(&properties);
        }
        metric(&radio_metrics, |stats| {
            if watch::valid(&radio_guard, fence)
                && stats
                    .radio
                    .as_ref()
                    .is_none_or(|sample| sample.seen <= seen)
            {
                if stats.boot.line == Some(view.line)
                    && stats.boot.registered.is_none()
                    && matches!(
                        radio.registration,
                        Some(
                            "home"
                                | "roaming"
                                | "home-sms-only"
                                | "roaming-sms-only"
                                | "home-csfb-not-preferred"
                                | "roaming-csfb-not-preferred"
                        )
                    )
                {
                    stats
                        .boot
                        .observe(view.line, true, crate::device_health::uptime());
                }
                stats.ims.observe(view.line, &radio);
                stats.radio = (radio != Radio::default()).then(|| RadioSample {
                    line: view.line,
                    seen,
                    guard: radio_guard,
                    fence,
                    value: Arc::new(radio),
                });
            }
        });
    });
    Ok(more)
}
async fn session(
    c: zbus::Connection,
    store: &Handle,
    _instance: &str,
    _connection_generation: u64,
    fingerprinter: &SimFingerprinter,
    metrics: &Metrics,
    bindings: Option<&Bindings>,
) -> Result<()> {
    let mut watcher = watch::Watcher::connect(&c).await?;
    metric(metrics, |s| s.subscriptions = true);
    // Persistent line identity is the broker UUID and MM owner, not the Core login instance.
    // Live guard/fence, authenticated instance and lease boot remain separate runtime barriers.
    let bus = zbus::fdo::DBusProxy::new(&c).await?;
    let bus_id = bus.get_id().await?;
    if bus_id.len() != 32 || !bus_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid broker identity".into());
    }
    let prefix = format!("mm:{bus_id}:{}", watcher.owner);
    let context = Context {
        owner: watcher.owner.clone(),
        prefix: prefix.clone(),
        fingerprinter,
        store,
        metrics,
        bindings,
    };
    let mut stable = Stable::default();
    let mut sources = Sources::default();
    let mut cached_modem = None;
    let mut consumed = 0;
    let mut source_reset = 0;
    let mut fence = 0;
    loop {
        let notice = watcher.receiver.borrow_and_update().clone();
        if notice.ended {
            return Err("watcher ended".into());
        }
        metric(metrics, |s| {
            s.signals = s
                .signals
                .saturating_add(notice.revision.saturating_sub(consumed))
        });
        if notice.reset_sources != source_reset {
            sources.reset_uncertain();
            source_reset = notice.reset_sources;
        }
        for (revision, path) in &notice.retired {
            if *revision > consumed {
                sources.retire(path);
            }
        }
        consumed = notice.revision;
        if notice.fence != fence {
            if let Some(b) = bindings {
                b.send_replace(None);
            }
            invalidate(store, format!("{prefix}:invalid:{}", notice.fence), metrics).await;
            stable.candidate = None;
            sources.reset();
            fence = notice.fence;
            cached_modem = None;
            metric(metrics, |s| {
                s.identity_invalidations = s.identity_invalidations.saturating_add(1)
            });
        }
        let guard = watcher.receiver.clone();
        let cycle = reconcile(
            &c,
            &context,
            &mut stable,
            &mut sources,
            &mut cached_modem,
            guard,
            (fence, consumed),
        );
        let result = tokio::time::timeout(
            Duration::from_secs(30),
            watch::checked(cycle, &mut watcher.receiver, fence),
        )
        .await;
        let more = match result {
            Ok(Ok(more)) => more,
            _ => {
                if watcher.receiver.borrow().fence != fence && !watcher.receiver.borrow().ended {
                    continue;
                }
                return Err("reconciliation unavailable".into());
            }
        };
        // Burst coalescing limits CPU; the signal task remains continuously polled during every wait/read.
        tokio::time::sleep(Duration::from_millis(200)).await;
        if watcher.receiver.borrow().revision != consumed {
            continue;
        }
        let observing = stable
            .candidate
            .as_ref()
            .is_some_and(|(_, _, since)| since.elapsed() < Duration::from_secs(2));
        let wait = if more {
            Duration::from_millis(1)
        } else if observing {
            Duration::from_secs(2)
        } else {
            Duration::from_secs(10)
        };
        let wait = wait.min(sources.retry_in(Instant::now()).unwrap_or(wait));
        tokio::select! {_=tokio::time::sleep(wait)=>{},changed=watcher.receiver.changed()=>{changed.map_err(|_|"watcher ended")?;}}
    }
}
pub async fn run(
    store: Handle,
    instance: String,
    fingerprinter: SimFingerprinter,
    metrics: Metrics,
    bindings: Option<Bindings>,
) {
    let mut generation = 0u64;
    let mut backoff = 1u64;
    loop {
        let Some(next) = generation.checked_add(1) else {
            return;
        };
        generation = next;
        // Builder setup is synchronous; only the actual connection future is timed.
        let conn = match zbus::connection::Builder::system() {
            Ok(b) => {
                tokio::time::timeout(
                    Duration::from_secs(5),
                    b.method_timeout(Duration::from_secs(5)).build(),
                )
                .await
            }
            Err(_) => {
                invalidate(&store, instance.clone(), &metrics).await;
                tokio::time::sleep(Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(30);
                continue;
            }
        };
        if let Ok(Ok(c)) = conn {
            let start = Instant::now();
            let _ = session(
                c,
                &store,
                &instance,
                generation,
                &fingerprinter,
                &metrics,
                bindings.as_ref(),
            )
            .await;
            if start.elapsed() > Duration::from_secs(30) {
                backoff = 1;
            }
        }
        if let Some(b) = &bindings {
            b.send_replace(None);
        }
        metric(&metrics, |s| {
            s.subscriptions = false;
            s.reconnects = s.reconnects.saturating_add(1);
        });
        invalidate(&store, instance.clone(), &metrics).await;
        tokio::time::sleep(Duration::from_secs(backoff)).await;
        backoff = (backoff * 2).min(30);
    }
}
#[cfg(test)]
pub(crate) async fn test_binding(
    connection: zbus::Connection,
    context: rustsimhub_storage::SendContext,
) -> (Binding, impl Drop) {
    let watcher = watch::Watcher::connect(&connection).await.unwrap();
    let s = snapshot(&connection, None, false).await.unwrap();
    (
        Binding {
            connection,
            context,
            iccid: s.iccid.unwrap(),
            sim: s.sim,
            guard: watcher.receiver.clone(),
            fence: 0,
            seen: Instant::now(),
        },
        watcher,
    )
}

#[cfg(test)]
pub(crate) fn test_radio_stats(line: LineEpoch) -> (Stats, impl Drop) {
    let (writer, guard) = tokio::sync::watch::channel(watch::Notice::default());
    let stats = Stats {
        radio: Some(RadioSample {
            line,
            seen: Instant::now(),
            guard,
            fence: 0,
            value: Arc::new(Radio {
                operator: Some("Test LTE".into()),
                operator_code: Some("46001".into()),
                signal_percent: Some(81),
                signal_rsrp: None,
                registration: Some("roaming"),
                access_technologies: vec!["lte"],
            }),
        }),
        ..Stats::default()
    };
    (stats, writer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lte_measurement_backfills_only_missing_percentage_on_a_polled_lte_radio() {
        let mut radio = Radio {
            access_technologies: vec!["lte"],
            ..Radio::default()
        };
        let properties = |rate, rsrp: f64| {
            let lte = HashMap::from([("rsrp".to_owned(), zbus::zvariant::Value::from(rsrp))]);
            let lte = OwnedValue::try_from(zbus::zvariant::Value::from(lte)).unwrap();
            HashMap::from([
                ("Rate".to_owned(), OwnedValue::from(rate)),
                ("Lte".to_owned(), lte),
            ])
        };
        radio.set_lte_signal(&properties(0u32, -98.0));
        assert_eq!(radio.signal_rsrp(), None);
        radio.set_lte_signal(&properties(15u32, f64::INFINITY));
        assert_eq!(radio.signal_rsrp(), None);
        radio.set_lte_signal(&properties(15u32, -112.4));
        assert_eq!(radio.signal_rsrp(), Some(-112));
        radio.signal_percent = Some(0);
        radio.set_lte_signal(&properties(15u32, -98.0));
        assert_eq!(radio.signal_rsrp(), Some(-112));
    }

    #[test]
    fn modem_radio_omits_stale_invalid_and_unrecognized_values() {
        use zbus::zvariant::Value;
        let signal =
            |percent: u32, recent| OwnedValue::try_from(Value::from((percent, recent))).unwrap();
        let properties = |value, mask| {
            HashMap::from([
                ("SignalQuality".into(), value),
                ("AccessTechnologies".into(), OwnedValue::from(mask)),
            ])
        };
        let mut radio = Radio::from_modem(&properties(signal(83, true), (1u32 << 14) | (1 << 15)));
        radio.set_3gpp(&HashMap::from([
            (
                "OperatorName".into(),
                OwnedValue::try_from(Value::from(" 中国联通 ")).unwrap(),
            ),
            (
                "OperatorCode".into(),
                OwnedValue::try_from(Value::from("46001")).unwrap(),
            ),
            ("RegistrationState".into(), OwnedValue::from(5u32)),
        ]));
        assert_eq!(
            serde_json::to_value(radio).unwrap(),
            serde_json::json!({
                "operator":"中国联通", "operator_code":"46001",
                "signal_percent":83, "access_technologies":["lte","5gnr"], "registration":"roaming"
            })
        );

        assert_eq!(
            Radio::from_modem(&properties(signal(0, true), 0)).signal_percent,
            Some(0)
        );
        for value in [
            signal(83, false),
            signal(101, true),
            OwnedValue::from(80u32),
        ] {
            let mut radio = Radio::from_modem(&properties(value, u32::MAX));
            radio.set_3gpp(&HashMap::from([
                (
                    "OperatorName".into(),
                    OwnedValue::try_from(Value::from("invalid\nname")).unwrap(),
                ),
                (
                    "OperatorCode".into(),
                    OwnedValue::try_from(Value::from("46x")).unwrap(),
                ),
                ("RegistrationState".into(), OwnedValue::from(4u32)),
            ]));
            assert_eq!(serde_json::to_value(radio).unwrap(), serde_json::json!({}));
        }
    }

    #[test]
    fn modem_radio_is_fenced_to_the_line_and_never_part_of_observer_diagnostics() {
        let line = LineEpoch(7);
        let (mut stats, writer) = test_radio_stats(line);
        assert!(stats.radio(line).is_some());
        assert!(stats.radio(LineEpoch(8)).is_none());
        let serialized = serde_json::to_value(&stats).unwrap();
        assert!(serialized.get("radio").is_none());
        assert!(!serialized.to_string().contains("Test LTE"));
        stats.radio.as_mut().unwrap().seen = Instant::now() - Duration::from_secs(16);
        assert!(stats.radio(line).is_none());
        stats.radio.as_mut().unwrap().seen = Instant::now();
        drop(writer);
        assert!(stats.radio(line).is_none());
    }

    #[test]
    fn pin2_and_puk2_allow_reads_only_in_operational_modem_state() {
        for lock in [1, 3, 5] {
            assert!(identity_readable(lock, 8));
            assert!(identity_readable(lock, 3));
            assert!(!identity_readable(lock, 2));
            assert!(!identity_readable(lock, -1));
            assert!(!identity_readable(lock, 99));
        }
        for lock in [0, 2, 4, 6, 16, 99] {
            assert!(!identity_readable(lock, 8));
        }
    }
    #[test]
    fn readiness_needs_monotonic_stability_and_resets_on_identity_or_backend_loss() {
        let mut s = Stable::default();
        let t = Instant::now();
        assert!(!s.observe("a", Some([1; 32]), t));
        assert!(!s.observe("a", Some([1; 32]), t + Duration::from_secs(1)));
        assert!(s.observe("a", Some([1; 32]), t + Duration::from_secs(2)));
        assert!(!s.observe("b", Some([1; 32]), t + Duration::from_secs(3)));
        assert!(!s.observe("b", Some([2; 32]), t + Duration::from_secs(5)));
        assert!(!s.observe("b", None, t + Duration::from_secs(8)));
        assert!(!s.observe("b", Some([2; 32]), t + Duration::from_secs(9)));
    }
}
