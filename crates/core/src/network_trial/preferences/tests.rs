// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const PATH: &str = "/org/freedesktop/NetworkManager/Settings/7";
fn string(s: &str) -> OwnedValue {
    zbus::zvariant::Str::from(s).into()
}
fn fixture() -> Settings {
    HashMap::from([
        (
            "connection".into(),
            HashMap::from([
                ("id".into(), string("RustSimHub Wi-Fi")),
                ("type".into(), string(WIFI)),
                (
                    "uuid".into(),
                    string("00000000-0000-4000-8000-000000000007"),
                ),
                ("interface-name".into(), string("wlan0")),
                ("autoconnect-priority".into(), 50i32.into()),
                ("autoconnect-retries".into(), 0i32.into()),
            ]),
        ),
        (
            WIFI.into(),
            HashMap::from([
                ("mode".into(), string("infrastructure")),
                (
                    "ssid".into(),
                    OwnedValue::try_from(zbus::zvariant::Value::from(b"lab wifi".to_vec()))
                        .unwrap(),
                ),
            ]),
        ),
        (
            SECURITY.into(),
            HashMap::from([("key-mgmt".into(), string("wpa-psk"))]),
        ),
        (
            "ipv4".into(),
            HashMap::from([("method".into(), string("auto"))]),
        ),
    ])
}

#[test]
fn revisions_follow_the_manager_the_version_and_exact_profile() {
    let s = fixture();
    let row = describe(&s, "original", PATH, 44, true).unwrap();
    assert!(row.active && row.auto_connect && row.revision.is_some());
    assert_eq!(row.priority, 50);
    assert_eq!(row.retries, 0);
    for (owner, version, path) in [
        ("original", 45, PATH),
        ("new", 44, PATH),
        ("original", 44, "/org/freedesktop/NetworkManager/Settings/8"),
    ] {
        let other = describe(&s, owner, path, version, true).unwrap();
        assert_eq!(row.profile_id, other.profile_id);
        assert_ne!(row.revision, other.revision);
    }
    let output = serde_json::to_string(&row).unwrap();
    for forbidden in [
        "original",
        "00000000-",
        "wlan0",
        "NetworkManager",
        "psk",
        "uuid",
        "password",
    ] {
        assert!(!output.contains(forbidden));
    }
    assert!(describe(&s, "old", PATH, 0, true)
        .unwrap()
        .revision
        .is_none());
    assert!(describe(&s, "x", "/foreign/7", 55, true).is_none());
}

#[test]
fn station_type_flags_and_origin_are_never_inferred_from_the_name() {
    for (group, key, value, hidden) in [
        (WIFI, "mode", string("ap"), true),
        ("connection", "type", string("gsm"), true),
        ("connection", "interface-name", string("wwan0"), true),
        (WIFI, "ssid", string("not byte array"), true),
        ("connection", "autoconnect", 0u32.into(), true),
        ("connection", "autoconnect", false.into(), false),
        ("connection", "id", string("RustSimHub station test"), false),
        (SECURITY, "key-mgmt", string("wpa-eap"), false),
        (SECURITY, "psk", string("never-export"), false),
        ("ipv4", "method", string("shared"), false),
        (SECURITY, "psk-flags", 2u32.into(), false),
    ] {
        let mut s = fixture();
        s.get_mut(group).unwrap().insert(key.into(), value);
        let profile = describe(&s, "test", PATH, 1, false);
        assert_eq!(profile.is_none(), hidden, "{key}");
        if let Some(row) = profile {
            assert!(row.revision.is_none(), "{key}");
            assert!(!serde_json::to_string(&row)
                .unwrap()
                .contains("never-export"));
        }
    }
}

#[test]
fn tiers_are_bounded_and_legacy_profiles_do_not_get_a_different_label() {
    assert_eq!(priority(WifiPreference::Preferred), 100);
    assert_eq!(priority(WifiPreference::Normal), 50);
    assert_eq!(priority(WifiPreference::Backup), 10);
    let mut s = fixture();
    s.get_mut("connection")
        .unwrap()
        .remove("autoconnect-priority");
    assert_eq!(describe(&s, "test", PATH, 7, true).unwrap().priority, 0);
}

// The real adapters below only see a private bus and synthetic stations.
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

const DEVICE: &str = "/org/freedesktop/NetworkManager/Devices/1";
const ACTIVE: &str = "/org/freedesktop/NetworkManager/ActiveConnection/1";
const OTHER: &str = "/org/freedesktop/NetworkManager/Settings/9";
fn object(s: &str) -> OwnedObjectPath {
    s.try_into().unwrap()
}
#[derive(Default)]
struct State {
    version: AtomicU64,
    writes: AtomicUsize,
    checkpoint: AtomicBool,
    call: AtomicBool,
    revoke: AtomicBool,
    lose_reply: AtomicBool,
    conflict: AtomicBool,
    unsaved: AtomicBool,
    saved: Mutex<Option<Settings>>,
}
struct Root(Arc<State>);
#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl Root {
    #[zbus(property)]
    fn checkpoints(&self) -> Vec<OwnedObjectPath> {
        if self.0.checkpoint.load(Ordering::Acquire) {
            vec![object("/checkpoint/1")]
        } else {
            vec![]
        }
    }
    fn get_device_by_ip_iface(&self, iface: &str) -> OwnedObjectPath {
        assert_eq!(iface, "wlan0");
        object(DEVICE)
    }
}
struct Device;
#[zbus::interface(name = "org.freedesktop.NetworkManager.Device")]
impl Device {
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn interface(&self) -> &str {
        "wlan0"
    }
    #[zbus(property)]
    fn state(&self) -> u32 {
        100
    }
    #[zbus(property)]
    fn managed(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn active_connection(&self) -> OwnedObjectPath {
        object(ACTIVE)
    }
}
struct Active;
#[zbus::interface(name = "org.freedesktop.NetworkManager.Connection.Active")]
impl Active {
    #[zbus(property)]
    fn connection(&self) -> OwnedObjectPath {
        object(OTHER)
    }
}
struct List;
#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings")]
impl List {
    fn list_connections(&self) -> Vec<OwnedObjectPath> {
        vec![object(PATH), object(OTHER)]
    }
}
struct Saved(Arc<State>, bool);
#[zbus::interface(name = "org.freedesktop.NetworkManager.Settings.Connection")]
impl Saved {
    #[zbus(property)]
    fn flags(&self) -> u32 {
        0
    }
    #[zbus(property)]
    fn unsaved(&self) -> bool {
        !self.1 && self.0.unsaved.load(Ordering::Acquire)
    }
    #[zbus(property)]
    fn version_id(&self) -> u64 {
        if self.1 {
            100
        } else {
            self.0.version.load(Ordering::Acquire)
        }
    }
    fn get_settings(&self) -> Settings {
        let mut s = fixture();
        if self.1 {
            s.get_mut("connection").unwrap().insert(
                "uuid".into(),
                string("00000000-0000-4000-8000-000000000009"),
            );
            s.get_mut(WIFI).unwrap().insert(
                "ssid".into(),
                OwnedValue::try_from(zbus::zvariant::Value::from(b"other".to_vec())).unwrap(),
            );
        } else if let Some(saved) = self.0.saved.lock().unwrap().as_ref() {
            s = saved
                .iter()
                .map(|(group, props)| {
                    (
                        group.clone(),
                        props
                            .iter()
                            .map(|(k, v)| (k.clone(), v.try_clone().unwrap()))
                            .collect(),
                    )
                })
                .collect();
        }
        s
    }
    #[zbus(name = "Update2")]
    fn update(&self, settings: Settings, flags: u32, args: Group) -> zbus::fdo::Result<Group> {
        assert!(!self.1, "must not edit the other profile");
        assert_eq!(flags, 0x41);
        assert_eq!(args.len(), 1);
        let expected = u64::try_from(&args["version-id"]).unwrap();
        assert_ne!(expected, 0);
        if self.0.conflict.load(Ordering::Acquire) {
            self.0.version.fetch_add(1, Ordering::AcqRel);
        }
        if self
            .0
            .version
            .compare_exchange(expected, expected + 1, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(zbus::fdo::Error::Failed("newer profile".into()));
        }
        let mut wanted = fixture();
        let changes = wanted.get_mut("connection").unwrap();
        changes.insert("autoconnect-priority".into(), 100i32.into());
        changes.insert("autoconnect-retries".into(), 2i32.into());
        assert_eq!(settings, wanted);
        self.0.writes.fetch_add(1, Ordering::AcqRel);
        *self.0.saved.lock().unwrap() = Some(settings);
        if self.0.lose_reply.load(Ordering::Acquire) {
            return Err(zbus::fdo::Error::Failed("lost reply".into()));
        }
        Ok(HashMap::new())
    }
}
struct Voice(Arc<State>);
#[zbus::interface(name = "org.freedesktop.ModemManager1.Modem.Voice")]
impl Voice {
    #[zbus(property)]
    fn calls(&self) -> Vec<OwnedObjectPath> {
        if self.0.call.load(Ordering::Acquire) {
            vec![object("/org/freedesktop/ModemManager1/Call/1")]
        } else {
            vec![]
        }
    }
}
struct Call;
#[zbus::interface(name = "org.freedesktop.ModemManager1.Call")]
impl Call {
    #[zbus(property)]
    fn state(&self) -> i32 {
        4
    }
}
struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
struct Bus {
    state: Arc<State>,
    nm: NetworkManager,
    _server: zbus::Connection,
    _daemon: Daemon,
    _dir: tempfile::TempDir,
}
impl Gate for Bus {
    async fn check(&self) -> Result<()> {
        if self.state.revoke.load(Ordering::Acquire) {
            Err(Error::Forbidden)
        } else {
            Ok(())
        }
    }
}
impl Bus {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("private.bus");
        let address = format!("unix:path={}", socket.display());
        let daemon = Daemon(
            Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--nopidfile"])
                .arg(format!("--address={address}"))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        timeout(Duration::from_secs(3), async {
            while !socket.exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let state = Arc::new(State::default());
        state.version.store(4, Ordering::Release);
        let server = zbus::connection::Builder::address(address.as_str())
            .unwrap()
            .name(NM)
            .unwrap()
            .name(MM)
            .unwrap()
            .serve_at(ROOT, Root(state.clone()))
            .unwrap()
            .serve_at(DEVICE, Device)
            .unwrap()
            .serve_at(ACTIVE, Active)
            .unwrap()
            .serve_at(LIST, List)
            .unwrap()
            .serve_at(PATH, Saved(state.clone(), false))
            .unwrap()
            .serve_at(OTHER, Saved(state.clone(), true))
            .unwrap()
            .serve_at(
                "/org/freedesktop/ModemManager1/Modem/0",
                Voice(state.clone()),
            )
            .unwrap()
            .serve_at("/org/freedesktop/ModemManager1/Call/1", Call)
            .unwrap()
            .build()
            .await
            .unwrap();
        let c = zbus::connection::Builder::address(address.as_str())
            .unwrap()
            .build()
            .await
            .unwrap();
        Self {
            state,
            nm: NetworkManager { c },
            _server: server,
            _daemon: daemon,
            _dir: dir,
        }
    }
    async fn edit(&self, old: &Inventory) -> Result<Value> {
        let target = old
            .entries
            .iter()
            .find(|e| e.path.as_str() == PATH)
            .unwrap();
        let req = Change {
            profile_id: target.profile.profile_id.clone(),
            revision: target.profile.revision.clone().unwrap(),
            preference: WifiPreference::Preferred,
        };
        let before = inventory(&self.nm).await?;
        change(&self.nm, self, before, req).await
    }
}
#[tokio::test]
async fn private_bus_updates_only_the_target_and_resolves_lost_ack_by_rereading() {
    let b = Bus::new().await;
    let old = inventory(&b.nm).await.unwrap();
    assert_eq!(old.entries.len(), 2);
    assert!(old.entries[0].profile.active);
    b.state.lose_reply.store(true, Ordering::Release);
    let result = b.edit(&old).await.unwrap();
    assert_eq!(result["outcome"], "observed");
    assert_eq!(result["profiles"][0]["priority"], 100);
    assert_eq!(result["profiles"][0]["active"], false);
    assert_eq!(result["profiles"][1]["active"], true);
    assert_eq!(b.edit(&old).await.unwrap()["outcome"], "stale");
    assert_eq!(
        b.edit(&inventory(&b.nm).await.unwrap()).await.unwrap()["outcome"],
        "unchanged"
    );
    assert_eq!(b.state.writes.load(Ordering::Acquire), 1);
}
#[tokio::test]
async fn private_bus_fences_calls_concurrent_edits_and_revoked_permissions() {
    let b = Bus::new().await;
    let old = inventory(&b.nm).await.unwrap();
    for denied in [&b.state.revoke, &b.state.call, &b.state.checkpoint] {
        denied.store(true, Ordering::Release);
        assert!(matches!(
            b.edit(&old).await,
            Err(Error::Forbidden | Error::Busy)
        ));
        denied.store(false, Ordering::Release);
    }
    b.state.unsaved.store(true, Ordering::Release);
    assert_eq!(inventory(&b.nm).await.unwrap().entries.len(), 1);
    assert_eq!(b.edit(&old).await.unwrap()["outcome"], "stale");
    b.state.unsaved.store(false, Ordering::Release);
    b.state.conflict.store(true, Ordering::Release);
    assert_eq!(b.edit(&old).await.unwrap()["outcome"], "stale");
    assert_eq!(b.state.writes.load(Ordering::Acquire), 0);
}

/// Exercise the same Rust profile writer, parser and Update2 payload against
/// NetworkManager itself. The outer test only starts the namespace helper.
/// The inner test knows one sandbox-only socket and never opens the host bus.
#[tokio::test]
#[ignore = "Requires bubblewrap, private user/network namespaces, dbus-daemon and NetworkManager"]
async fn wifi_profiles_real_nm_retains_psk_and_fences_old_revisions() {
    use std::fs;
    use std::path::Path;
    let exe = std::env::current_exe().unwrap();
    if exe != Path::new("/rsh-wifi-check") {
        let result = Command::new("python3")
            .arg("-I")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tools/test-wifi-priority-isolated.py"
            ))
            .arg(exe)
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }
    assert_eq!(fs::read_to_string("/run/rsh-wifi-lab").unwrap(), "isolated");
    assert!(!Path::new("/run/dbus/system_bus_socket").exists());
    let c = zbus::connection::Builder::address("unix:path=/run/rsh-wifi.bus")
        .unwrap()
        .build()
        .await
        .unwrap();
    let nm = NetworkManager { c };
    let owner = nm.owner(NM).await.unwrap();
    let st = nm.proxy(&owner, LIST, SETTINGS).await.unwrap();
    let initial: Vec<OwnedObjectPath> = st.call("ListConnections", &()).await.unwrap();
    assert!(initial.is_empty());
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).unwrap();
    let password = format!("{:032x}", u128::from_be_bytes(bytes));
    let retained = |file: &str| {
        file.lines()
            .any(|line| line.strip_prefix("psk=") == Some(password.as_str()))
    };
    let saved = provision::saved_wifi_fixture("Lab station", &password, &"fe".repeat(16));
    let path: OwnedObjectPath = st.call("AddConnection", &(saved,)).await.unwrap();
    let proxy = fresh(&nm, &owner, path.as_str()).await.unwrap();
    assert!(!proxy.get_property::<bool>("Unsaved").await.unwrap());
    assert_eq!(proxy.get_property::<u32>("Flags").await.unwrap(), 0);
    let version = proxy.get_property::<u64>("VersionId").await.unwrap();
    let settings: Settings = proxy.call("GetSettings", &()).await.unwrap();
    assert!(!settings[SECURITY].contains_key("psk"));
    let current = describe(&settings, &owner, path.as_str(), version, false).unwrap();
    assert!(current.revision.is_some());
    assert_eq!((current.priority, current.retries), (50, 0));
    let dir = "/etc/NetworkManager/system-connections";
    let files: Vec<_> = fs::read_dir(dir).unwrap().collect();
    assert_eq!(files.len(), 1);
    let file = files[0].as_ref().unwrap().path();
    let before = fs::read_to_string(&file).unwrap();
    assert!(retained(&before));
    let stale: Settings = proxy.call("GetSettings", &()).await.unwrap();
    let update = priority_update(settings, version, priority(WifiPreference::Preferred)).unwrap();
    proxy.call::<_, _, Group>("Update2", &update).await.unwrap();
    let after = fs::read_to_string(&file).unwrap();
    assert!(retained(&after));
    let old = priority_update(stale, version, priority(WifiPreference::Backup)).unwrap();
    let err = proxy
        .call::<_, _, Group>("Update2", &old)
        .await
        .unwrap_err();
    assert!(
        matches!(err,zbus::Error::MethodError(name,..) if name.as_str()=="org.freedesktop.NetworkManager.Settings.VersionIdMismatch")
    );
    assert!(after == fs::read_to_string(&file).unwrap());
    let version2 = proxy.get_property::<u64>("VersionId").await.unwrap();
    assert_ne!(version2, version);
    let final_map: Settings = proxy.call("GetSettings", &()).await.unwrap();
    let observed = describe(&final_map, &owner, path.as_str(), version2, false).unwrap();
    assert_eq!((observed.priority, observed.retries), (100, 2));
    assert_ne!(current.revision, observed.revision);
    assert_eq!(current.profile_id, observed.profile_id);
    assert_eq!(final_map, update.0);
    fs::write("/run/rsh-wifi-ok", b"passed").unwrap();
}
