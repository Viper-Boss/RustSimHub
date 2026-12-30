// SPDX-License-Identifier: AGPL-3.0-only
//! Authenticated finite projection of a Root monitor; no shells or hardware descriptors.
use rustsimhub_auth::{Auth, Error};
use rustsimhub_policy::Scope;
use rustsimhub_wire::AuthCommand;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
mod mobile_data;

const INPUT: &str = "/run/rustsimhub-network-input";
const STATUS: &str = "/run/rustsimhub-network/status.json";
static WRITER: Mutex<()> = Mutex::new(());
static SMS_CHANGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const SMS_SAMPLE: &str = "/run/rustsimhub-network/sim-sms-storage.json";

// Signal a fixed, read-only sampler. No paths, identities or message data
// are supplied to the service. The periodic sampler remains the fallback.
pub(crate) fn sms_changed() {
    let Ok(raw) = fs::read_to_string("/proc/uptime") else {
        return;
    };
    let Some(seconds) = raw
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
    else {
        return;
    };
    let changed = (seconds * 1000.) as u64;
    SMS_CHANGED.fetch_max(changed, std::sync::atomic::Ordering::SeqCst);
    let _ = write_input("sms-refresh", &changed.to_string(), &json!(changed));
}

fn refreshed(changed: u64, sample: &Value, status: &Value) -> bool {
    sample["sampled_at_ms"]
        .as_u64()
        .is_some_and(|t| t >= changed)
        && sample["boot"].as_str().is_some()
        && sample["boot"] == status["boot_id"]
        && sample["capacity"].is_object()
        && sample["capacity"] == status["sms_storage"]
}

#[test]
fn sim_refresh_hides_old_counts_until_sampler_and_agent_agree() {
    let mut status = json!({"boot_id":"a","sms_storage":{"used_slots":50,"total_slots":50}});
    let sample =
        json!({"boot":"a","sampled_at_ms":12,"capacity":{"used_slots":48,"total_slots":50}});
    assert!(!refreshed(10, &sample, &status));
    status["sms_storage"] = sample["capacity"].clone();
    assert!(!refreshed(13, &sample, &status));
    assert!(refreshed(11, &sample, &status));
    status["boot_id"] = json!("b");
    assert!(!refreshed(11, &sample, &status));
}
type Result<T> = rustsimhub_auth::Result<T>;
pub(crate) fn read_status(path: &Path, uid: u32, mode: u32) -> Result<Value> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
        .map_err(|_| Error::Io)?;
    let m = f.metadata().map_err(|_| Error::Io)?;
    if !m.is_file()
        || m.uid() != uid
        || m.mode() & 0o777 != mode
        || m.nlink() != 1
        || m.len() > 60000
    {
        return Err(Error::Forbidden);
    }
    let mut b = vec![];
    f.take(60001).read_to_end(&mut b).map_err(|_| Error::Io)?;
    if b.len() > 60000 {
        return Err(Error::InvalidInput);
    }
    serde_json::from_slice(&b).map_err(|_| Error::InvalidInput)
}
pub(crate) fn snapshot() -> Result<Value> {
    let mut v = read_status(Path::new(STATUS), 0, 0o640)?;
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").map_err(|_| Error::Io)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Io)?
        .as_secs();
    let sampled = v["sample_unix_seconds"].as_u64().ok_or(Error::Io)?;
    if v["schema"] != 1
        || v["boot_id"].as_str() != Some(boot.trim())
        || sampled > now + 2
        || now.saturating_sub(sampled) > 30
    {
        return Err(Error::Io);
    }
    // The browser clock may differ from the modem host. Report age using
    // the same clock and boot check that admitted this snapshot.
    v["sample_age_seconds"] = now.saturating_sub(sampled).into();
    use std::sync::atomic::Ordering;
    let changed = SMS_CHANGED.load(Ordering::SeqCst);
    if changed != 0 {
        if read_status(Path::new(SMS_SAMPLE), 0, 0o640).is_ok_and(|s| refreshed(changed, &s, &v)) {
            let _ = SMS_CHANGED.compare_exchange(changed, 0, Ordering::SeqCst, Ordering::SeqCst);
        } else {
            v["sms_storage"] = Value::Null;
            v["sms_storage_pending"] = Value::Bool(true);
        }
    }
    Ok(v)
}

// The optional network agent may be absent. WLAN counters are passive and
// never grant access to policy, active probes or modem controls.
pub(crate) fn wifi_counters(root: &Path) -> Option<Value> {
    fn number(path: &Path) -> Option<u64> {
        let mut raw = String::new();
        fs::File::open(path)
            .ok()?
            .take(32)
            .read_to_string(&mut raw)
            .ok()?;
        let n = raw.trim_end();
        if n.len() > 20 || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        n.parse().ok()
    }
    let index = number(&root.join("ifindex"))?;
    if index == 0 {
        return None;
    }
    let changes = number(&root.join("carrier_changes"))?;
    if number(&root.join("carrier"))? != 1 {
        return None;
    }
    let rx = number(&root.join("statistics/rx_bytes"))?;
    let tx = number(&root.join("statistics/tx_bytes"))?;
    if number(&root.join("ifindex"))? != index || number(&root.join("carrier_changes"))? != changes
    {
        return None;
    }
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let at = START.get_or_init(Instant::now).elapsed().as_millis() as u64;
    Some(json!({
        "at_ms":at, "ifindex":index, "link_generation":changes,
        "rx_bytes":rx.to_string(), "tx_bytes":tx.to_string()
    }))
}

fn diagnostics(agent: Result<Value>, wlan: &Path) -> Value {
    let mut status = agent.unwrap_or_else(
        |_| json!({"schema":1,"available":false,"reason":"网络监测服务未启动或数据已过期"}),
    );
    // Only attach counters from this read, even if an agent cached a similar field.
    if let Some(fields) = status.as_object_mut() {
        fields.remove("wifi_counters");
        fields
            .entry("mobile_data")
            .or_insert_with(mobile_data::unavailable);
        if let Some(counters) = wifi_counters(wlan) {
            fields.insert("wifi_counters".into(), counters);
        }
    }
    status
}

fn publish(
    request_id: &str,
    enabled: bool,
    limit_bytes: u64,
    reset_day: u8,
    acknowledge_meter_gap: bool,
) -> Result<()> {
    if request_id.len() != 36
        || !request_id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-')
        || !(1..=31).contains(&reset_day)
        || !(1..=100 * 1024 * 1024 * 1024 * 1024u64).contains(&limit_bytes)
    {
        return Err(Error::InvalidInput);
    }
    let _guard = WRITER.try_lock().map_err(|_| Error::Busy)?;
    let status = snapshot()?;
    if status["last_request_id"] == request_id {
        return Ok(());
    }
    let uptime = uptime_ms()?;
    let value = json!({"schema":1,"request_id":request_id,"boot_id":status["boot_id"],"expires_uptime_ms":uptime+15000,"policy":{"enabled":enabled,"limit_bytes":limit_bytes,"reset_day":reset_day},"acknowledge_meter_gap":acknowledge_meter_gap});
    write_input("policy.json", request_id, &value)
}
fn uptime_ms() -> Result<u64> {
    fs::read_to_string("/proc/uptime")
        .map_err(|_| Error::Io)?
        .split('.')
        .next()
        .ok_or(Error::Io)?
        .parse::<u64>()
        .ok()
        .and_then(|v| v.checked_mul(1000))
        .ok_or(Error::Io)
}
fn write_input(file: &str, request_id: &str, value: &Value) -> Result<()> {
    let dir = Path::new(INPUT);
    let m = fs::symlink_metadata(dir).map_err(|_| Error::Io)?;
    if !m.is_dir()
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.mode() & 0o777 != 0o750
        || m.gid() != 0
    {
        return Err(Error::Forbidden);
    }
    let tmp = dir.join(format!(".{file}-{request_id}.pending"));
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o640)
        .open(&tmp)
        .map_err(|_| Error::Io)?;
    f.set_permissions(fs::Permissions::from_mode(0o640))
        .map_err(|_| Error::Io)?;
    f.write_all(&serde_json::to_vec(&value).map_err(|_| Error::InvalidInput)?)
        .map_err(|_| Error::Io)?;
    f.sync_all().map_err(|_| Error::Io)?;
    drop(f);
    fs::rename(tmp, dir.join(file)).map_err(|_| Error::Io)?;
    Ok(())
}
const ROAMING_CONFIRMATION_DELAY: Duration = Duration::from_secs(10);
const ROAMING_CONFIRMATION_LIFETIME: Duration = Duration::from_secs(60);

struct RoamingConfirmation {
    session: [u8; 32],
    code: String,
    version: String,
    prepared: Instant,
}
impl RoamingConfirmation {
    fn matches(
        &self,
        token: &str,
        version: &str,
        confirmation: Option<&str>,
        now: Instant,
    ) -> bool {
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let age = now.saturating_duration_since(self.prepared);
        Some(self.code.as_str()) == confirmation
            && self.session == digest
            && self.version == version
            && age >= ROAMING_CONFIRMATION_DELAY
            && age < ROAMING_CONFIRMATION_LIFETIME
    }
}
static ROAMING_CONFIRMATION: Mutex<Option<RoamingConfirmation>> = Mutex::new(None);

fn random_hex() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Error::Io)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn random_request_id() -> Result<String> {
    let raw = random_hex()?;
    Ok(format!(
        "{}-{}-4{}-8{}-{}",
        &raw[..8],
        &raw[8..12],
        &raw[12..15],
        &raw[15..18],
        &raw[18..30]
    ))
}
fn roaming_state() -> Value {
    snapshot()
        .ok()
        .and_then(|v| v.get("data_roaming").cloned())
        .filter(Value::is_object)
        .unwrap_or_else(
            || json!({"available":false,"reason":"设备网络服务暂未提供国际数据漫游控制"}),
        )
}
fn prepare_roaming(token: String) -> Result<Value> {
    let state = roaming_state();
    let version = state["version"]
        .as_str()
        .filter(|v| v.len() == 64)
        .ok_or(Error::InvalidInput)?;
    if state["available"] != true || state["enabled"] != false {
        return Err(Error::InvalidInput);
    }
    let code = random_hex()?;
    *ROAMING_CONFIRMATION.try_lock().map_err(|_| Error::Busy)? = Some(RoamingConfirmation {
        session: Sha256::digest(token.as_bytes()).into(),
        code: code.clone(),
        version: version.into(),
        prepared: Instant::now(),
    });
    Ok(json!({
        "confirmation":code,
        "version":version,
        "expires_in_seconds":ROAMING_CONFIRMATION_LIFETIME.as_secs()
    }))
}
fn set_roaming(token: &str, enabled: bool, confirmation: Option<&str>) -> Result<Value> {
    let _writer = WRITER.try_lock().map_err(|_| Error::Busy)?;
    let state = snapshot()?;
    let roaming = &state["data_roaming"];
    let version = roaming["version"]
        .as_str()
        .filter(|v| v.len() == 64)
        .ok_or(Error::InvalidInput)?;
    if roaming["available"] != true {
        return Err(Error::InvalidInput);
    }
    let mut confirmed = ROAMING_CONFIRMATION.try_lock().map_err(|_| Error::Busy)?;
    if enabled {
        let valid = confirmed
            .as_ref()
            .is_some_and(|pending| pending.matches(token, version, confirmation, Instant::now()));
        if !valid {
            return Err(Error::Forbidden);
        }
    }
    *confirmed = None;
    let raw = random_hex()?;
    let id = format!(
        "{}-{}-{}-{}-{}",
        &raw[..8],
        &raw[8..12],
        &raw[12..16],
        &raw[16..20],
        &raw[20..]
    );
    let value = json!({"request_id":id,"boot_id":state["boot_id"],"expires_uptime_ms":uptime_ms()?+15000,"version":version,"enabled":enabled});
    write_input("roaming.json", &id, &value)?;
    Ok(json!({"request_id":id,"state":"pending"}))
}

pub(crate) async fn authorized(auth: Arc<Mutex<Auth>>, command: AuthCommand) -> Result<Value> {
    tokio::task::spawn_blocking(move || {
        let mut a = auth.try_lock().map_err(|_| Error::Busy)?;
        match command {
            AuthCommand::NetworkDiagnostics { token } => {
                let principal = a.authorize(&token, Scope::NetworkManage)?;
                drop(a);
                let status = diagnostics(snapshot(), Path::new("/sys/class/net/wlan0"));
                if auth
                    .try_lock()
                    .map_err(|_| Error::Busy)?
                    .authorize(&token, Scope::NetworkManage)?
                    != principal
                {
                    return Err(Error::Forbidden);
                }
                Ok(status)
            }
            AuthCommand::SetNetworkPolicy {
                token,
                request_id,
                enabled,
                limit_bytes,
                reset_day,
                acknowledge_meter_gap,
            } => {
                a.recent_network_owner(&token)?;
                publish(
                    &request_id,
                    enabled,
                    limit_bytes,
                    reset_day,
                    acknowledge_meter_gap,
                )?;
                Ok(json!({"request_id":request_id,"state":"pending","apn_activated":false}))
            }
            AuthCommand::DataRoamingStatus { token } => {
                let owner = a.owner_session(&token)?;
                drop(a);
                let state = roaming_state();
                if auth
                    .try_lock()
                    .map_err(|_| Error::Busy)?
                    .owner_session(&token)?
                    != owner
                {
                    return Err(Error::Forbidden);
                }
                Ok(state)
            }
            AuthCommand::PrepareDataRoaming { token } => {
                a.recent_owner(&token)?;
                prepare_roaming(token)
            }
            AuthCommand::SetDataRoaming {
                token,
                enabled,
                confirmation,
            } => {
                a.recent_owner(&token)?;
                set_roaming(&token, enabled, confirmation.as_deref())
            }
            AuthCommand::PrepareMobileData { token, version } => {
                a.recent_network_owner(&token)?;
                mobile_data::prepare(&token, version)
            }
            AuthCommand::SetMobileData {
                token,
                enabled,
                version,
                confirmation,
            } => {
                a.recent_network_owner(&token)?;
                mobile_data::set(&token, enabled, &version, confirmation.as_deref())
            }
            _ => Err(Error::InvalidInput),
        }
    })
    .await
    .map_err(|_| Error::Busy)?
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn passive_wifi_reports_only_live_complete_counters() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("statistics")).unwrap();
        assert!(wifi_counters(root).is_none());
        for (file, value) in [
            ("carrier", "1\n"),
            ("ifindex", "3\n"),
            ("carrier_changes", "2\n"),
            ("statistics/rx_bytes", "18446744073709551615\n"),
            ("statistics/tx_bytes", "0\n"),
        ] {
            fs::write(root.join(file), value).unwrap();
        }
        let counters = wifi_counters(root).unwrap();
        assert_eq!(counters["rx_bytes"], u64::MAX.to_string());
        assert_eq!(counters["tx_bytes"], "0");
        assert_eq!(counters["link_generation"], 2);
        assert_eq!(counters["ifindex"], 3);
        assert!(counters["at_ms"].is_u64());
        assert_eq!(counters.as_object().unwrap().len(), 5);
        let passive = diagnostics(Err(Error::Io), root);
        assert_eq!(passive["available"], false);
        assert!(passive.get("policy").is_none());
        assert_eq!(passive["mobile_data"]["available"], false);
        assert_eq!(passive["wifi_counters"]["rx_bytes"], u64::MAX.to_string());
        let agent = json!({"schema":1,"available":true,"rx_bytes_per_second":10,
            "wifi_counters":{"rx_bytes":"stale"}});
        let dual = diagnostics(Ok(agent.clone()), root);
        assert_eq!(dual["available"], true);
        assert_eq!(dual["rx_bytes_per_second"], 10);
        assert_eq!(dual["wifi_counters"]["rx_bytes"], u64::MAX.to_string());
        for (file, value) in [
            ("carrier", "0"),
            ("ifindex", "0"),
            ("statistics/rx_bytes", "18446744073709551616"),
            ("statistics/tx_bytes", "missing"),
            ("carrier_changes", "-1"),
        ] {
            let path = root.join(file);
            let original = fs::read(&path).unwrap();
            fs::write(&path, value).unwrap();
            assert!(wifi_counters(root).is_none());
            let disconnected = diagnostics(Ok(agent.clone()), root);
            assert!(disconnected.get("wifi_counters").is_none());
            assert_eq!(disconnected["rx_bytes_per_second"], 10);
            fs::write(path, original).unwrap();
        }
    }

    #[test]
    fn roaming_confirmation_is_required_current_and_session_bound() {
        let now = Instant::now();
        let pending = RoamingConfirmation {
            session: Sha256::digest(b"owner-session").into(),
            code: "proof".into(),
            version: "sim-profile".into(),
            prepared: now,
        };
        let ready = now + Duration::from_secs(10);
        assert!(!pending.matches(
            "owner-session",
            "sim-profile",
            Some("proof"),
            ready - Duration::from_millis(1)
        ));
        assert!(pending.matches("owner-session", "sim-profile", Some("proof"), ready));
        assert!(!pending.matches("owner-session", "sim-profile", None, ready));
        assert!(!pending.matches("other-session", "sim-profile", Some("proof"), ready));
        assert!(!pending.matches("owner-session", "new-sim-profile", Some("proof"), ready));
        assert!(!pending.matches(
            "owner-session",
            "sim-profile",
            Some("proof"),
            now + Duration::from_secs(60)
        ));
    }
    #[test]
    fn status_rejects_links_permissions_oversize_and_invalid_json() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("status");
        fs::write(&p, b"{}").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        let uid = rustix::process::geteuid().as_raw();
        assert!(read_status(&p, uid, 0o600).is_ok());
        assert!(read_status(&p, uid, 0o640).is_err());
        let link = d.path().join("link");
        std::os::unix::fs::symlink(&p, &link).unwrap();
        assert!(read_status(&link, uid, 0o600).is_err());
        fs::hard_link(&p, d.path().join("hard")).unwrap();
        assert!(read_status(&p, uid, 0o600).is_err());
        fs::remove_file(d.path().join("hard")).unwrap();
        fs::write(&p, vec![b' '; 60001]).unwrap();
        assert!(read_status(&p, uid, 0o600).is_err());
        fs::write(&p, b"not-json").unwrap();
        assert!(read_status(&p, uid, 0o600).is_err());
    }
}
