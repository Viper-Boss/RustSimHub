// SPDX-License-Identifier: AGPL-3.0-only
//! SIM records stay separate from the local inbox. No Send method here.
use crate::observer::Binding;
use rustsimhub_auth::{Auth, Error};
use rustsimhub_wire::SimRecord;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::watch, time::timeout};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Str};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const SM: u32 = 1;
const ME: u32 = 2;
const WEEK: u64 = 7 * 86400;
const BATCH: usize = 20;
const PREFIX: &str = "/org/freedesktop/ModemManager1/SMS/";

#[zbus::proxy(interface = "org.freedesktop.ModemManager1.Modem.Messaging")]
trait Mailbox {
    fn list(&self) -> zbus::Result<Vec<OwnedObjectPath>>;
    #[zbus(property)]
    fn default_storage(&self) -> zbus::Result<u32>;
    #[zbus(property)]
    fn supported_storages(&self) -> zbus::Result<Vec<u32>>;
    #[zbus(name = "SetDefaultStorage")]
    fn prefer(&self, storage: u32) -> zbus::Result<()>;
    fn delete(&self, path: &OwnedObjectPath) -> zbus::Result<()>;
    fn create(&self, properties: HashMap<String, OwnedValue>) -> zbus::Result<OwnedObjectPath>;
}
#[zbus::proxy(interface = "org.freedesktop.ModemManager1.Sms")]
trait Draft {
    fn store(&self, storage: u32) -> zbus::Result<()>;
}

async fn mailbox(b: &Binding) -> Result<MailboxProxy<'_>> {
    Ok(MailboxProxy::builder(&b.connection)
        .destination(b.context.owner.clone())?
        .path(b.context.modem.clone())?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await?)
}
type Props = HashMap<String, OwnedValue>;
async fn props(b: &Binding, path: &OwnedObjectPath) -> Result<Props> {
    Ok(zbus::fdo::PropertiesProxy::builder(&b.connection)
        .destination(b.context.owner.clone())?
        .path(path.clone())?
        .build()
        .await?
        .get_all("org.freedesktop.ModemManager1.Sms".try_into()?)
        .await?)
}
fn num(p: &Props, k: &str) -> Result<u32> {
    Ok(u32::try_from(p.get(k).ok_or("absent")?)?)
}
fn field<'a>(p: &'a Props, k: &str) -> Result<&'a str> {
    Ok(<&str>::try_from(p.get(k).ok_or("absent")?)?)
}
fn index(path: &OwnedObjectPath) -> Result<u32> {
    Ok(path.as_str().strip_prefix(PREFIX).ok_or("path")?.parse()?)
}
fn record(b: &Binding, path: &OwnedObjectPath, p: &Props) -> Result<Option<Value>> {
    let state = num(p, "State")?;
    if num(p, "Storage")? != SM || !matches!(state, 1 | 3 | 5) {
        return Ok(None);
    }
    let number = field(p, "Number")?;
    let text = field(p, "Text")?;
    let timestamp = field(p, "Timestamp")?;
    let data = Vec::<u8>::try_from(p.get("Data").ok_or("absent")?.try_clone()?)?;
    if number.len() > 256 || text.len() > 4096 || data.len() > 4096 || timestamp.len() > 128 {
        return Err("oversize".into());
    }
    let revision = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(
            b.context.fingerprint,
            b.context.line.0,
            &b.context.owner,
            path.as_str(),
            state,
            num(p, "PduType")?,
            number,
            timestamp,
            text,
            &data
        ))?)
    );
    Ok(Some(
        json!({"index":index(path)?,"revision":revision,"number":number,"text":text,"timestamp":timestamp,"binary":!data.is_empty(),"draft":state==1,"sent":state==5}),
    ))
}
#[derive(Clone)]
pub(crate) struct Reader {
    rx: watch::Receiver<Option<Binding>>,
    lock: Arc<tokio::sync::Mutex<()>>,
}
fn authorize(auth: &Mutex<Auth>, token: &str, b: &Binding) -> rustsimhub_auth::Result<()> {
    let mut a = auth.try_lock().map_err(|_| Error::Busy)?;
    a.owner_session(token)?;
    let view = a.line_status(token)?;
    if !b.valid()
        || view.line != b.context.line
        || view.status != rustsimhub_storage::LineStatus::Ready
    {
        return Err(Error::Forbidden);
    }
    Ok(())
}
// If the modem already has the message, delete it through Messaging.Delete.
// A raw part removal there would leave its in-memory multipart object stale.
fn overlaps(row: &Value, message: &Value) -> bool {
    let Some(number) = row["number"].as_str() else {
        return true;
    };
    let Some(text) = row["text"].as_str() else {
        return true;
    };
    let normalize = |s: &str| s.trim_start_matches('+').to_string();
    let same_sender = message["number"]
        .as_str()
        .is_some_and(|s| normalize(s) == normalize(number));
    let same_body = message["text"].as_str().is_some_and(|s| s.contains(text));
    same_sender && same_body
}

async fn mark_indexed(b: &Binding, value: &mut Value) -> Result<()> {
    let rows = value["rows"].as_array_mut().ok_or("slot list")?;
    if rows.is_empty() {
        return Ok(());
    }
    let m = mailbox(b).await?;
    let rev = b.revision();
    let paths = m.list().await?;
    if paths.len() > 4096 {
        return Err("too many".into());
    }
    for path in paths {
        let p = props(b, &path).await?;
        if num(&p, "Storage")? != SM {
            continue;
        }
        if num(&p, "State")? == 2 {
            return Err("receiving".into());
        }
        let Some(message) = record(b, &path, &p)? else {
            continue;
        };
        for row in rows.iter_mut() {
            if !row["unsupported"].as_bool().unwrap_or(false) && overlaps(row, &message) {
                row["indexed"] = true.into();
                row.as_object_mut().ok_or("slot")?.remove("revision");
            }
        }
    }
    if b.revision() != rev {
        return Err("changed".into());
    }
    Ok(())
}
async fn inspect_slots(b: &Binding, offset: u16) -> rustsimhub_auth::Result<Value> {
    let card = b.card_tag();
    let mut v = tokio::task::spawn_blocking(move || {
        crate::sim_pin::directory(card, SimRecord::Slots { offset })
    })
    .await
    .map_err(|_| Error::Busy)??;
    if !matches!(
        timeout(Duration::from_secs(5), mark_indexed(b, &mut v)).await,
        Ok(Ok(()))
    ) {
        for row in v["rows"].as_array_mut().ok_or(Error::Busy)? {
            row["protected"] = true.into();
            row.as_object_mut().ok_or(Error::Busy)?.remove("revision");
        }
    }
    Ok(v)
}

#[test]
fn indexed_sms_parts_use_normal_deletion() {
    let row = json!({"number":"1234","text":"part"});
    assert!(overlaps(
        &row,
        &json!({"number":"+1234","text":"multipart"})
    ));
    assert!(!overlaps(&row, &json!({"number":"1234","text":"other"})));
    assert!(!overlaps(&row, &json!({"number":"5678","text":"part"})));
}
impl Reader {
    pub fn new(rx: watch::Receiver<Option<Binding>>) -> Self {
        Self {
            rx,
            lock: Default::default(),
        }
    }
    fn current(&self) -> Option<Binding> {
        self.rx.borrow().clone().filter(|b| b.valid())
    }
    pub async fn handle(
        &self,
        auth: &Mutex<Auth>,
        token: &str,
        line: u64,
        contacts: bool,
        request: SimRecord,
    ) -> rustsimhub_auth::Result<Value> {
        let b = self
            .current()
            .filter(|b| b.context.line.0 == line)
            .ok_or(Error::Forbidden)?;
        authorize(auth, token, &b)?;
        let _lock = self.lock.try_lock().map_err(|_| Error::Busy)?;
        if !request.valid(contacts) || !b.fresh().await {
            return Err(Error::Forbidden);
        }
        authorize(auth, token, &b)?;
        let refresh =
            !contacts && !matches!(request, SimRecord::List { .. } | SimRecord::Slots { .. });
        let result = if let SimRecord::Slots { offset } = request {
            let v = inspect_slots(&b, offset).await?;
            if !b.fresh().await {
                return Err(Error::Forbidden);
            }
            v
        } else if contacts || matches!(request, SimRecord::DeleteSlot { .. }) {
            if let SimRecord::DeleteSlot {
                index,
                ref revision,
            } = request
            {
                let view = inspect_slots(&b, index - 1).await?;
                if !view["rows"].as_array().is_some_and(|rows| {
                    rows.iter().any(|r| {
                        r["index"] == index && r["revision"].as_str() == Some(revision.as_str())
                    })
                }) || !b.fresh().await
                {
                    return Err(Error::Forbidden);
                }
                authorize(auth, token, &b)?;
            }
            let card = b.card_tag();
            let outcome =
                tokio::task::spawn_blocking(move || crate::sim_pin::directory(card, request)).await;
            if refresh {
                crate::network_diagnostics::sms_changed();
            }
            let value = outcome.map_err(|_| Error::Busy)??;
            if !b.fresh().await {
                return Err(Error::Forbidden);
            }
            value
        } else {
            let outcome =
                timeout(Duration::from_secs(10), self.sms(&b, auth, token, request)).await;
            // A draft may have been stored before a later verification failed.
            if refresh {
                crate::network_diagnostics::sms_changed();
            }
            outcome.map_err(|_| Error::Busy)?.map_err(|_| Error::Busy)?
        };
        authorize(auth, token, &b)?;
        Ok(result)
    }
    async fn sms(
        &self,
        b: &Binding,
        auth: &Mutex<Auth>,
        token: &str,
        req: SimRecord,
    ) -> Result<Value> {
        let m = mailbox(b).await?;
        let rev = b.revision();
        let mut paths = m.list().await?;
        if paths.len() > 4096 {
            return Err("too many".into());
        }
        paths.sort_by_key(|p| index(p).unwrap_or(u32::MAX));
        if let SimRecord::List { offset } = req {
            let mut rows = vec![];
            let mut n = usize::from(offset);
            for path in paths.iter().skip(n).take(32) {
                n += 1;
                let p = props(b, path).await?;
                if let Some(row) = record(b, path, &p)? {
                    if !b.object_valid(path.as_str(), rev) {
                        return Err("changed".into());
                    }
                    rows.push(row);
                    if rows.len() == 6 {
                        break;
                    }
                }
            }
            let next = (n < paths.len()).then_some(n);
            return Ok(json!({"rows":rows,"next":next,"storage":m.default_storage().await?}));
        }
        let (id, key) = match &req {
            SimRecord::Edit {
                index, revision, ..
            }
            | SimRecord::Delete { index, revision } => (*index, revision),
            _ => unreachable!(),
        };
        let path = paths
            .iter()
            .find(|p| index(p).ok() == Some(id))
            .ok_or("missing")?;
        let check = || async {
            let row = record(b, path, &props(b, path).await?)?.ok_or("not SIM")?;
            if row["revision"].as_str() != Some(key.as_str())
                || !b.fresh().await
                || !b.object_valid(path.as_str(), rev)
                || authorize(auth, token, b).is_err()
            {
                return Err("changed".into());
            }
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(row)
        };
        let original = check().await?;
        if let SimRecord::Edit {
            ref number,
            ref text,
            ..
        } = req
        {
            if original["binary"] != false {
                return Err("binary".into());
            }
            let values = HashMap::from([
                (
                    "number".into(),
                    OwnedValue::from(Str::from(number.as_str())),
                ),
                ("text".into(), OwnedValue::from(Str::from(text.as_str()))),
            ]);
            let new = m.create(values).await?;
            if !b.valid() || paths.contains(&new) || index(&new).is_err() {
                return Err("changed".into());
            }
            let draft = DraftProxy::builder(&b.connection)
                .destination(b.context.owner.clone())?
                .path(new.clone())?
                .build()
                .await?;
            if !b.fresh().await || authorize(auth, token, b).is_err() {
                return Err("changed".into());
            }
            draft.store(SM).await?;
            let saved = record(b, &new, &props(b, &new).await?)?.ok_or("missing draft")?;
            if saved["draft"] != true
                || saved["number"].as_str() != Some(number)
                || saved["text"].as_str() != Some(text)
                || !b.object_valid(new.as_str(), rev)
            {
                return Err("verify".into());
            }
            // A received/sent record is immutable evidence. Edit as a new unsent draft.
            if original["draft"] != true {
                return Ok(json!({"saved_copy":true}));
            }
            check().await?;
        }
        m.delete(path).await?;
        if m.list().await?.contains(path) {
            return Err("unconfirmed".into());
        }
        Ok(json!({"ok":true}))
    }
}

#[derive(Default)]
struct Pressure {
    line: Option<u64>,
    since: u64,
    seen: u64,
}
impl Pressure {
    fn sample(&mut self, line: u64) -> Option<u64> {
        let now = crate::device_health::uptime()?.saturating_mul(1000);
        if self.line != Some(line) {
            self.line = Some(line);
            self.since = now + 1000;
        }
        let raw = crate::network_diagnostics::read_status(
            std::path::Path::new("/run/rustsimhub-network/sim-sms-storage.json"),
            0,
            0o640,
        )
        .ok()?;
        let status = crate::network_diagnostics::snapshot().ok()?;
        self.validate(now, &raw, &status)
    }
    fn validate(&self, now: u64, raw: &Value, status: &Value) -> Option<u64> {
        let time = raw["sampled_at_ms"].as_u64()?;
        let used = raw["capacity"]["used_slots"].as_u64()?;
        let total = raw["capacity"]["total_slots"].as_u64()?;
        (raw["boot"] == status["boot_id"]
            && raw["capacity"] == status["sms_storage"]
            && time >= self.since
            && time > self.seen
            && time <= now + 1000
            && now.saturating_sub(time) <= 300000
            && (1..=254).contains(&total)
            && used <= total
            && (used > 45 || used * 10 >= total * 9))
            .then_some(time)
    }
}
#[test]
fn sim_pressure_requires_fresh_sample_and_relative_or_absolute_limit() {
    let mut p = Pressure {
        since: 1000,
        ..Pressure::default()
    };
    let sample =
        |n| json!({"sampled_at_ms":1200,"capacity":{"used_slots":n,"total_slots":50},"boot":"a"});
    let check = |p: &Pressure, t, n| {
        p.validate(
            t,
            &sample(n),
            &json!({"boot_id":"a","sms_storage":sample(n)["capacity"]}),
        )
    };
    let capacity = |used: u64, total: u64| {
        let cap = json!({"used_slots":used,"total_slots":total});
        p.validate(
            1500,
            &json!({"sampled_at_ms":1200,"capacity":cap,"boot":"a"}),
            &json!({"boot_id":"a","sms_storage":cap}),
        )
    };
    for (used, total) in [(27, 30), (30, 30), (36, 40), (45, 50), (46, 100)] {
        assert_eq!(capacity(used, total), Some(1200));
    }
    for (used, total) in [
        (0, 0),
        (26, 30),
        (35, 40),
        (44, 50),
        (45, 100),
        (31, 30),
        (255, 255),
        (u64::MAX, u64::MAX),
    ] {
        assert_eq!(capacity(used, total), None);
    }
    assert_eq!(check(&p, 1500, 45), Some(1200));
    assert_eq!(check(&p, 1500, 46), Some(1200));
    assert_eq!(check(&p, 1500, 51), None);
    assert_eq!(check(&p, 400000, 50), None);
    p.seen = 1200;
    assert_eq!(check(&p, 1500, 50), None);
}
fn eligible(storage: u32, at: i64, now: u64, pressure: bool) -> bool {
    matches!(storage, SM | ME)
        && at > 0
        && now >= at as u64
        && (now - at as u64 >= WEEK || (pressure && storage == SM))
}
async fn prefer_device(b: &Binding, m: &MailboxProxy<'_>) -> Result<()> {
    if m.default_storage().await? != ME
        && m.supported_storages().await?.contains(&ME)
        && b.fresh().await
    {
        m.prefer(ME).await?;
        if m.default_storage().await? != ME {
            return Err("storage unchanged".into());
        }
    }
    Ok(())
}
async fn cycle(
    reader: &Reader,
    auth: &Mutex<Auth>,
    store: &rustsimhub_storage::Handle,
    f: &crate::forwarding::Controller,
    pressure: &mut Pressure,
) -> Result<()> {
    let Some(b) = reader.current() else {
        *pressure = Pressure::default();
        return Ok(());
    };
    if !b.fresh().await {
        return Ok(());
    }
    let m = mailbox(&b).await?;
    // Older MM may not implement SetDefaultStorage. Retention still applies.
    let _ = prefer_device(&b, &m).await;
    let sample = pressure.sample(b.context.line.0);
    let proofs = auth
        .try_lock()
        .ok()
        .and_then(|a| f.sim_delivery_times(&a))
        .unwrap_or_default();
    if proofs.is_empty() {
        return Ok(());
    }
    let rev = b.revision();
    let paths = m.list().await?;
    let copies = store.sim_copies(
        b.context.clone(),
        paths.iter().map(ToString::to_string).collect(),
        proofs,
    )?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    purge(&b, &m, rev, copies, now, sample, pressure).await
}
async fn purge(
    b: &Binding,
    m: &MailboxProxy<'_>,
    rev: u64,
    copies: Vec<rustsimhub_storage::SimCopy>,
    now: u64,
    sample: Option<u64>,
    pressure: &mut Pressure,
) -> Result<()> {
    // One resample per batch, including partial failure or cancellation.
    struct Resample(bool);
    impl Drop for Resample {
        fn drop(&mut self) {
            if self.0 {
                crate::network_diagnostics::sms_changed();
            }
        }
    }
    let mut resample = Resample(false);
    let mut count = 0;
    for c in copies {
        if count >= BATCH || !b.valid() {
            break;
        }
        if !eligible(SM, c.confirmed_at, now, sample.is_some()) {
            continue;
        }
        let path = OwnedObjectPath::try_from(c.path.as_str())?;
        if !b.object_valid(&c.path, rev) {
            continue;
        }
        let p = props(b, &path).await?;
        let storage = num(&p, "Storage")?;
        if !eligible(storage, c.confirmed_at, now, sample.is_some()) {
            continue;
        }
        let Some(s) = crate::observer::decode_message(&p, c.path.clone(), b.context.line)
            .ok()
            .flatten()
        else {
            continue;
        };
        if s.sender.trim().is_empty()
            || s.timestamp.trim().is_empty()
            || (s.text.is_empty() && s.data.is_empty())
        {
            continue;
        }
        let hash: [u8; 32] = Sha256::digest(serde_json::to_vec(&(
            s.sender,
            s.timestamp,
            s.text,
            s.data,
        ))?)
        .into();
        if hash != c.hash || !b.fresh().await || !b.object_valid(&c.path, rev) {
            continue;
        }
        if let Some(t) = sample {
            pressure.seen = t
        }
        resample.0 |= storage == SM;
        m.delete(&path).await?;
        count += 1;
    }
    Ok(())
}
pub(crate) async fn run(
    reader: Reader,
    auth: Arc<Mutex<Auth>>,
    store: rustsimhub_storage::Handle,
    controller: Option<crate::forwarding::Controller>,
) {
    let Some(f) = controller else {
        return std::future::pending::<()>().await;
    };
    let mut pressure = Pressure::default();
    let mut initial = reader.rx.clone();
    if initial
        .wait_for(|b| b.as_ref().is_some_and(Binding::valid))
        .await
        .is_err()
    {
        return std::future::pending::<()>().await;
    }
    loop {
        if let Ok(_lock) = reader.lock.try_lock() {
            let _ = timeout(
                Duration::from_secs(12),
                cycle(&reader, &auth, &store, &f, &mut pressure),
            )
            .await;
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}
#[test]
fn only_confirmed_within_policy() {
    assert!(eligible(SM, 1, 1 + WEEK, false));
    assert!(eligible(ME, 1, 1 + WEEK, false));
    assert!(!eligible(SM, 1, WEEK, false));
    assert!(eligible(SM, 1, 2, true));
    assert!(!eligible(ME, 1, 2, true));
    assert!(!eligible(SM, 0, WEEK, true));
    assert!(!eligible(SM, 3, 2, true));
    assert!(!eligible(3, 1, WEEK + 1, true));
}

#[cfg(test)]
mod checks {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    const MODEM: &str = "/org/freedesktop/ModemManager1/Modem/0";
    struct Inbox(Arc<AtomicU32>, Arc<Mutex<Vec<String>>>);
    #[zbus::interface(name = "org.freedesktop.ModemManager1.Modem.Messaging")]
    impl Inbox {
        #[zbus(property)]
        fn default_storage(&self) -> u32 {
            self.0.load(Ordering::Relaxed)
        }
        #[zbus(property)]
        fn supported_storages(&self) -> Vec<u32> {
            vec![SM, ME]
        }
        #[zbus(name = "SetDefaultStorage")]
        fn prefer(&self, x: u32) {
            self.0.store(x, Ordering::Relaxed)
        }
        fn delete(&self, path: OwnedObjectPath) {
            self.1.lock().unwrap().push(path.to_string())
        }
        fn list(&self) -> Vec<OwnedObjectPath> {
            vec![]
        }
    }
    #[tokio::test]
    async fn sim_live_objects_are_bounded_and_card_change_stops_deletes() {
        use crate::observer::{checks::peers, test_binding};
        let (server, client, identity) = peers().await;
        let storage = Arc::new(AtomicU32::new(SM));
        let deleted = Arc::new(Mutex::new(vec![]));
        crate::observer::checks::remove_messaging(&server).await;
        server
            .object_server()
            .at(MODEM, Inbox(storage.clone(), deleted.clone()))
            .await
            .unwrap();
        let (b, _watcher) = test_binding(
            client,
            rustsimhub_storage::SendContext {
                line: rustsimhub_domain::LineEpoch(1),
                owner: ":1.20".into(),
                modem: MODEM.into(),
                backend: "fake".into(),
                fingerprint: [1; 32],
            },
        )
        .await;
        let m = mailbox(&b).await.unwrap();
        prefer_device(&b, &m).await.unwrap();
        assert_eq!(storage.load(Ordering::Relaxed), ME);
        let path = OwnedObjectPath::try_from(format!("{PREFIX}0001")).unwrap();
        let row = record(&b, &path, &props(&b, &path).await.unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(row["index"], 1);
        assert_eq!(row["text"], r"汉字\n🙂");
        let hash: [u8; 32] = Sha256::digest(
            serde_json::to_vec(&("synthetic", "synthetic time", r"汉字\n🙂", Vec::<u8>::new()))
                .unwrap(),
        )
        .into();
        let copies = || {
            (1..=25)
                .map(|i| rustsimhub_storage::SimCopy {
                    path: format!("{PREFIX}{i:04}"),
                    hash: if i == 1 { [0; 32] } else { hash },
                    confirmed_at: 1,
                })
                .collect()
        };
        let mut pressure = Pressure::default();
        purge(&b, &m, b.revision(), copies(), WEEK, None, &mut pressure)
            .await
            .unwrap();
        assert!(deleted.lock().unwrap().is_empty());
        purge(
            &b,
            &m,
            b.revision(),
            copies(),
            WEEK,
            Some(17),
            &mut pressure,
        )
        .await
        .unwrap();
        assert_eq!(pressure.seen, 17);
        assert_eq!(deleted.lock().unwrap().len(), 20);
        assert!(deleted.lock().unwrap()[0].ends_with("0002"));
        *identity.lock().unwrap() = "9999999999999999999".into();
        purge(
            &b,
            &m,
            b.revision(),
            copies(),
            WEEK + 1,
            None,
            &mut pressure,
        )
        .await
        .unwrap();
        assert_eq!(deleted.lock().unwrap().len(), 20);
    }
}
