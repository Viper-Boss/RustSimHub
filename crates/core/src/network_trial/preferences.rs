// SPDX-License-Identifier: AGPL-3.0-only
//! Owner-managed, next-connection preferences for persistent station profiles.
//! The browser never supplies an NM path, a settings map, an SSID or a key.
use super::*;
use rustsimhub_wire::{AuthCommand, WifiPreference};
use serde_json::{json, Value};
use std::collections::HashSet;

type Group = HashMap<String, OwnedValue>;
type Settings = HashMap<String, Group>;
const LIST: &str = "/org/freedesktop/NetworkManager/Settings";
const SETTINGS: &str = "org.freedesktop.NetworkManager.Settings";
const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const WIFI: &str = "802-11-wireless";
const SECURITY: &str = "802-11-wireless-security";
const RETRIES: i32 = 2;
static READERS: Semaphore = Semaphore::const_new(2);

fn priority(preference: WifiPreference) -> i32 {
    match preference {
        WifiPreference::Preferred => 100,
        WifiPreference::Normal => 50,
        WifiPreference::Backup => 10,
    }
}

struct Change {
    profile_id: String,
    revision: String,
    preference: WifiPreference,
}

#[derive(Serialize)]
struct Profile {
    profile_id: String,
    // A missing revision is read-only. A zero version must never be sent to NM.
    revision: Option<String>,
    ssid: String,
    active: bool,
    hidden: bool,
    auto_connect: bool,
    priority: i32,
    retries: i32,
}

struct Entry {
    profile: Profile,
    settings: Settings,
    path: OwnedObjectPath,
    version: u64,
}

fn text<'a>(group: &'a Group, key: &str) -> Option<&'a str> {
    group.get(key).and_then(|v| <&str>::try_from(v).ok())
}

fn boolean(group: &Group, key: &str, default: bool) -> Option<bool> {
    group
        .get(key)
        .map_or(Some(default), |v| bool::try_from(v).ok())
}

fn integer(group: &Group, key: &str, default: i32) -> Option<i32> {
    group
        .get(key)
        .map_or(Some(default), |v| i32::try_from(v).ok())
}

fn settings_path(path: &str) -> bool {
    path.strip_prefix("/org/freedesktop/NetworkManager/Settings/")
        .is_some_and(|s| !s.is_empty() && s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit()))
}

// Device-owned WPA personal station profiles only. Other saved Wi-Fi networks
// remain visible, but never turn off auto-connect or modify a trial/secret.
fn editable(settings: &Settings, connection: &Group) -> bool {
    let Some(security) = settings.get(SECURITY) else {
        return false;
    };
    text(connection, "id") == Some("RustSimHub Wi-Fi")
        && text(connection, "interface-name") == Some("wlan0")
        && text(security, "key-mgmt") == Some("wpa-psk")
        && !security.contains_key("psk")
        && security
            .get("psk-flags")
            .is_none_or(|v| u32::try_from(v).ok() == Some(0))
        && settings.get("ipv4").and_then(|ip| text(ip, "method")) == Some("auto")
        && settings.keys().all(|key| {
            matches!(
                key.as_str(),
                "connection" | WIFI | SECURITY | "ipv4" | "ipv6" | "proxy"
            )
        })
}

fn describe(
    settings: &Settings,
    generation: &str,
    path: &str,
    version: u64,
    active: bool,
) -> Option<Profile> {
    let connection = settings.get("connection")?;
    let wireless = settings.get(WIFI)?;
    if text(connection, "type") != Some(WIFI)
        || (wireless.contains_key("mode") && text(wireless, "mode") != Some("infrastructure"))
        || (connection.contains_key("interface-name")
            && text(connection, "interface-name") != Some("wlan0"))
        || !settings_path(path)
    {
        return None;
    }
    let uuid = text(connection, "uuid")?;
    if uuid.len() != 36
        || !uuid.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    let ssid: Vec<u8> = wireless.get("ssid")?.try_clone().ok()?.try_into().ok()?;
    let ssid = String::from_utf8(ssid).ok()?;
    if ssid.is_empty() || ssid.len() > 32 || ssid.chars().any(char::is_control) {
        return None;
    }
    let hidden = boolean(wireless, "hidden", false)?;
    let auto_connect = boolean(connection, "autoconnect", true)?;
    let priority = integer(connection, "autoconnect-priority", 0)?;
    let retries = integer(connection, "autoconnect-retries", -1)?;
    if !(-999..=999).contains(&priority) || retries < -1 {
        return None;
    }
    let profile_id = format!(
        "{:x}",
        Sha256::digest(format!("rsh-wifi-profile-v1\0{uuid}\0{ssid}"))
    );
    let revision = (version > 0 && auto_connect && editable(settings, connection)).then(|| {
        format!("{:x}", Sha256::digest(format!(
            "rsh-wifi-revision-v1\0{generation}\0{path}\0{version}\0{profile_id}\0{priority}\0{retries}"
        )))
    });
    Some(Profile {
        profile_id,
        revision,
        ssid,
        active,
        hidden,
        auto_connect,
        priority,
        retries,
    })
}

struct Inventory {
    owner: String,
    generation: String,
    active: Option<OwnedObjectPath>,
    entries: Vec<Entry>,
}

impl Inventory {
    fn view(&self, outcome: &str) -> Value {
        let profiles: Vec<_> = self.entries.iter().map(|item| &item.profile).collect();
        json!({"schema":1,"profiles":profiles,"outcome":outcome})
    }
    fn find(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.profile.profile_id == id)
    }
}

async fn fresh<'a>(
    nm: &'a NetworkManager,
    owner: &'a str,
    path: &'a str,
) -> Result<zbus::Proxy<'a>> {
    zbus::proxy::Builder::<zbus::Proxy<'a>>::new(&nm.c)
        .destination(owner)
        .map_err(|_| Error::Io)?
        .path(path)
        .map_err(|_| Error::Io)?
        .interface(PROFILE)
        .map_err(|_| Error::Io)?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .map_err(|_| Error::Io)
}

async fn station(nm: &NetworkManager, owner: &str) -> Result<Option<OwnedObjectPath>> {
    let root = nm.proxy(owner, ROOT, NM).await?;
    let checkpoints: Vec<OwnedObjectPath> = root
        .get_property("Checkpoints")
        .await
        .map_err(|_| Error::Io)?;
    if !checkpoints.is_empty() {
        return Err(Error::Busy);
    }
    let path: OwnedObjectPath = root
        .call("GetDeviceByIpIface", &("wlan0",))
        .await
        .map_err(|_| Error::Io)?;
    if !path
        .as_str()
        .starts_with("/org/freedesktop/NetworkManager/Devices/")
    {
        return Err(Error::Forbidden);
    }
    let device = nm
        .proxy(
            owner,
            path.as_str(),
            "org.freedesktop.NetworkManager.Device",
        )
        .await?;
    if device.get_property::<u32>("DeviceType").await.ok() != Some(2)
        || device
            .get_property::<String>("Interface")
            .await
            .as_deref()
            .ok()
            != Some("wlan0")
        || device.get_property::<bool>("Managed").await.ok() != Some(true)
    {
        return Err(Error::Forbidden);
    }
    match device
        .get_property::<u32>("State")
        .await
        .map_err(|_| Error::Io)?
    {
        100 => Ok(Some(nm.active_profile(owner, &path).await?)),
        30 => Ok(None),
        _ => Err(Error::Busy),
    }
}

async fn inventory(nm: &NetworkManager) -> Result<Inventory> {
    let bus_id = zbus::fdo::DBusProxy::new(&nm.c)
        .await
        .map_err(|_| Error::Io)?
        .get_id()
        .await
        .map_err(|_| Error::Io)?;
    let owner = nm.owner(NM).await?;
    let generation = format!("{bus_id}:{owner}");
    let active = station(nm, &owner).await?;
    let paths: Vec<OwnedObjectPath> = nm
        .proxy(&owner, LIST, SETTINGS)
        .await?
        .call("ListConnections", &())
        .await
        .map_err(|_| Error::Io)?;
    if paths.len() > 64 {
        return Err(Error::Forbidden);
    }
    let mut entries = Vec::new();
    let mut ids = HashSet::new();
    for path in paths {
        if !settings_path(path.as_str()) {
            return Err(Error::Forbidden);
        }
        let proxy = fresh(nm, &owner, path.as_str()).await?;
        let version = proxy.get_property::<u64>("VersionId").await.unwrap_or(0);
        if proxy
            .get_property::<bool>("Unsaved")
            .await
            .map_err(|_| Error::Io)?
            || proxy
                .get_property::<u32>("Flags")
                .await
                .map_err(|_| Error::Io)?
                != 0
        {
            continue;
        }
        let settings: Settings = proxy
            .call("GetSettings", &())
            .await
            .map_err(|_| Error::Io)?;
        let Some(profile) = describe(
            &settings,
            &generation,
            path.as_str(),
            version,
            active.as_ref() == Some(&path),
        ) else {
            continue;
        };
        if !ids.insert(profile.profile_id.clone()) {
            return Err(Error::Forbidden);
        }
        if version != 0 && proxy.get_property::<u64>("VersionId").await.ok() != Some(version) {
            return Err(Error::Busy);
        }
        drop(proxy);
        entries.push(Entry {
            profile,
            settings,
            path,
            version,
        });
    }
    if nm.owner(NM).await? != owner || station(nm, &owner).await? != active {
        return Err(Error::Busy);
    }
    entries.sort_by_key(|entry| {
        let p = &entry.profile;
        (
            !p.auto_connect,
            std::cmp::Reverse(p.priority),
            !p.active,
            p.ssid.clone(),
        )
    });
    Ok(Inventory {
        owner,
        generation,
        active,
        entries,
    })
}

struct Owner {
    auth: Arc<Mutex<Auth>>,
    token: String,
    expected: Principal,
}

async fn recent_owner(auth: Arc<Mutex<Auth>>, token: String) -> Result<Principal> {
    tokio::task::spawn_blocking(move || {
        auth.try_lock()
            .map_err(|_| Error::Busy)?
            .recent_network_owner(&token)
    })
    .await
    .map_err(|_| Error::Busy)?
}
impl Gate for Owner {
    async fn check(&self) -> Result<()> {
        if recent_owner(self.auth.clone(), self.token.clone()).await? != self.expected {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
}

fn priority_update(
    mut settings: Settings,
    version: u64,
    level: i32,
) -> Result<(Settings, u32, Group)> {
    if version == 0 {
        return Err(Error::Forbidden);
    }
    // Only two non-secret settings change. NM preserves stored credentials
    // when the entire settings dictionary contains no secrets. Do not fetch,
    // construct or return any credentials, even for a currently active SSID.
    let conn = settings.get_mut("connection").ok_or(Error::Forbidden)?;
    conn.insert("autoconnect-priority".into(), level.into());
    conn.insert("autoconnect-retries".into(), RETRIES.into());
    // TO_DISK | NO_REAPPLY. No disconnect, activation, checkpoint creation or
    // fallback to an unversioned write on older NetworkManager versions.
    let args = HashMap::from([("version-id".to_owned(), OwnedValue::from(version))]);
    Ok((settings, 0x41, args))
}

async fn change(
    nm: &NetworkManager,
    gate: &impl Gate,
    mut before: Inventory,
    request: Change,
) -> Result<Value> {
    let selected = before
        .entries
        .iter()
        .position(|e| e.profile.profile_id == request.profile_id);
    let Some(index) = selected else {
        return Ok(before.view("stale"));
    };
    let candidate = &before.entries[index];
    if candidate.version == 0 || candidate.profile.revision.as_deref() != Some(&request.revision) {
        return Ok(before.view("stale"));
    }
    let level = priority(request.preference);
    if candidate.profile.priority == level && candidate.profile.retries == RETRIES {
        return Ok(before.view("unchanged"));
    }
    let mm = nm.owner(MM).await?;
    nm.idle_calls(&mm).await?;
    if station(nm, &before.owner).await? != before.active || nm.owner(NM).await? != before.owner {
        return Err(Error::Busy);
    }
    let entry = before.entries.swap_remove(index);
    let proxy = fresh(nm, &before.owner, entry.path.as_str()).await?;
    let update = priority_update(entry.settings, entry.version, level)?;
    gate.check().await?;
    let reply = proxy.call::<_, _, Group>("Update2", &update).await;
    drop(proxy);
    // A timeout is ambiguous. Only reconcile by reading; do not replay.
    gate.check().await?;
    let after = inventory(nm).await?;
    gate.check().await?;
    if before.generation != after.generation || before.active != after.active {
        return Err(Error::Busy);
    }
    let observed = after.find(&request.profile_id).map(|e| &e.profile);
    let outcome = if observed.is_some_and(|p| {
        p.priority == level
            && p.retries == RETRIES
            && p.revision.is_some()
            && p.revision.as_deref() != Some(&request.revision)
    }) {
        if reply.is_ok() {
            "saved"
        } else {
            "observed"
        }
    } else if observed.is_none_or(|p| p.revision.as_deref() != Some(&request.revision)) {
        "stale"
    } else {
        "unconfirmed"
    };
    Ok(after.view(outcome))
}

pub async fn authorized(auth: Arc<Mutex<Auth>>, command: AuthCommand) -> Result<Value> {
    let (token, edit) = match command {
        AuthCommand::WifiProfiles { token } => (token, None),
        AuthCommand::SetWifiPreference {
            token,
            profile_id,
            revision,
            preference,
        } => (
            token,
            Some(Change {
                profile_id,
                revision,
                preference,
            }),
        ),
        _ => return Err(Error::InvalidInput),
    };
    let expected = recent_owner(auth.clone(), token.clone()).await?;
    if !provision::enabled() {
        return Err(Error::Forbidden);
    }
    let gate = Owner {
        auth,
        token,
        expected,
    };
    let _slot = READERS.try_acquire().map_err(|_| Error::Busy)?;
    let _network = if edit.is_some() {
        Some(
            crate::coordination::global()
                .network()
                .map_err(|_| Error::Busy)?,
        )
    } else {
        None
    };
    timeout(Duration::from_secs(9), async {
        let nm = NetworkManager {
            c: zbus::Connection::system().await.map_err(|_| Error::Io)?,
        };
        let before = inventory(&nm).await?;
        gate.check().await?;
        if let Some(request) = edit {
            change(&nm, &gate, before, request).await
        } else {
            Ok(before.view("read"))
        }
    })
    .await
    .map_err(|_| Error::Busy)?
}

#[cfg(test)]
mod tests;
