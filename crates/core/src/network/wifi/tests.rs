// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

#[test]
fn station_scan_requires_a_new_completion_and_omits_stale_access_points() {
    assert!(scan_completed(8_000, 12_500, 10_500, 12_500));
    assert!(!scan_completed(8_000, 8_000, 10_500, 12_500));
    assert!(!scan_completed(8_000, 9_000, 10_500, 12_500));
    assert!(!scan_completed(8_000, 12_501, 10_500, 12_500));
    for (seconds, fresh) in [
        (-1i32, false),
        (9, false),
        (10, true),
        (12, true),
        (13, false),
    ] {
        let ap = HashMap::from([("LastSeen".to_owned(), OwnedValue::from(seconds))]);
        assert_eq!(seen_during_scan(&ap, 10_500, 12_500), fresh);
    }
}
use ed25519_dalek::{Signer, SigningKey};
use rustsimhub_auth::Identity;
use rustsimhub_storage::Store;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn ap(ssid: &[u8], strength: u8, rsn: u32, flags: u32) -> HashMap<String, OwnedValue> {
    HashMap::from([
        (
            "Ssid".into(),
            OwnedValue::try_from(zbus::zvariant::Value::from(ssid.to_vec())).unwrap(),
        ),
        ("Strength".into(), strength.into()),
        ("RsnFlags".into(), rsn.into()),
        ("WpaFlags".into(), 0u32.into()),
        ("Flags".into(), flags.into()),
        ("Mode".into(), 2u32.into()),
        ("Frequency".into(), 2412u32.into()),
    ])
}
#[test]
fn display_choices_are_finite_utf8_safe_and_never_silently_allow_other_security() {
    for ssid in [&[][..], &[255][..], b"bad\0name", &[b'x'; 33]] {
        assert!(network(&ap(ssid, 20, 0x100, 1), false).unwrap().is_none());
    }
    assert!(network(&ap(b"synthetic", 101, 0x100, 1), false).is_err());
    for (rsn, flags, selectable) in [
        (0x100, 1, true),
        (0, 0, false),
        (0x200, 1, false),
        (0x400, 1, false),
        (0, 1, false),
    ] {
        assert_eq!(
            network(&ap(b"synthetic", 60, rsn, flags), false)
                .unwrap()
                .unwrap()
                .selectable,
            selectable
        );
    }
    let mut rows = Vec::new();
    for n in 0..40 {
        rows.push(
            network(&ap(format!("synthetic-{n}").as_bytes(), n, 0x100, 1), false)
                .unwrap()
                .unwrap(),
        );
    }
    let mut duplicate = rows[0].clone();
    duplicate.strength = 99;
    duplicate.connected = true;
    rows.push(duplicate);
    let value = catalogue(rows, 2, true);
    assert!(value.truncated);
    assert_eq!(value.networks.len(), 32);
    assert_eq!(value.networks[0].ssid, "synthetic-0");
    assert_eq!(value.networks[0].strength, 99);
    assert!(value.networks[0].connected);
    let path: OwnedObjectPath = format!("{AP_PREFIX}1").try_into().unwrap();
    assert!(ap_paths_valid(std::slice::from_ref(&path)));
    assert!(!ap_paths_valid(&[path.clone(), path.clone()]));
    assert!(!ap_paths_valid(&vec![path; 129]));
    assert!(!ap_paths_valid(&["/foreign/1".try_into().unwrap()]));
}
struct Bus {
    calls: AtomicUsize,
    change: bool,
}
#[zbus::interface(name = "org.freedesktop.DBus")]
impl Bus {
    fn get_name_owner(&self, _name: &str) -> zbus::names::OwnedUniqueName {
        let at = self.calls.fetch_add(1, Ordering::SeqCst);
        if self.change && at > 0 {
            ":1.52"
        } else {
            ":1.51"
        }
        .try_into()
        .unwrap()
    }
}
struct Manager;
#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl Manager {
    fn get_devices(&self) -> Vec<OwnedObjectPath> {
        vec!["/org/freedesktop/NetworkManager/Devices/1"
            .try_into()
            .unwrap()]
    }
    #[zbus(property)]
    fn wireless_enabled(&self) -> bool {
        true
    }
}
struct Wifi;
#[zbus::interface(name = "org.freedesktop.NetworkManager.Device")]
impl Wifi {
    #[zbus(property)]
    fn device_type(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn managed(&self) -> bool {
        true
    }
}
struct Wireless {
    reads: AtomicUsize,
    change: bool,
    invalid_paths: bool,
    requested_at: AtomicU64,
    mode: u32,
}
#[zbus::interface(name = "org.freedesktop.NetworkManager.Device.Wireless")]
impl Wireless {
    fn request_scan(&self, options: HashMap<String, OwnedValue>) -> zbus::fdo::Result<()> {
        if self.mode != 2 || !options.is_empty() || self.requested_at.load(Ordering::Relaxed) != 0 {
            return Err(zbus::fdo::Error::Failed("unexpected scan".into()));
        }
        self.requested_at
            .store(uptime_ms().unwrap(), Ordering::Relaxed);
        Ok(())
    }
    fn get_all_access_points(&self) -> Vec<OwnedObjectPath> {
        vec![if self.invalid_paths {
            "/foreign/1".to_owned()
        } else {
            format!("{AP_PREFIX}1")
        }
        .try_into()
        .unwrap()]
    }
    #[zbus(property)]
    fn active_access_point(&self) -> OwnedObjectPath {
        format!("{AP_PREFIX}1").try_into().unwrap()
    }
    #[zbus(property)]
    fn mode(&self) -> u32 {
        self.mode
    }
    #[zbus(property)]
    fn last_scan(&self) -> i64 {
        let requested_at = self.requested_at.load(Ordering::Relaxed);
        if requested_at != 0 {
            return requested_at as i64;
        }
        let at = self.reads.fetch_add(1, Ordering::SeqCst);
        if self.change {
            1000 + at as i64
        } else {
            1000
        }
    }
}
struct AccessPoint;
#[zbus::interface(name = "org.freedesktop.NetworkManager.AccessPoint")]
impl AccessPoint {
    #[zbus(property)]
    fn ssid(&self) -> Vec<u8> {
        "合成 <img src=x>".as_bytes().to_vec()
    }
    #[zbus(property)]
    fn strength(&self) -> u8 {
        81
    }
    #[zbus(property)]
    fn flags(&self) -> u32 {
        1
    }
    #[zbus(property)]
    fn rsn_flags(&self) -> u32 {
        0x100
    }
    #[zbus(property)]
    fn wpa_flags(&self) -> u32 {
        0
    }
    #[zbus(property)]
    fn mode(&self) -> u32 {
        2
    }
    #[zbus(property)]
    fn frequency(&self) -> u32 {
        2412
    }
    #[zbus(property)]
    fn hw_address(&self) -> String {
        "private synthetic BSSID".into()
    }
}
#[tokio::test]
async fn cached_dbus_catalogue_is_owner_pinned_and_scan_consistent_without_write_methods() {
    for (owner_change, scan_change, invalid_paths, scan, mode) in [
        (false, false, false, false, 2),
        (true, false, false, false, 2),
        (false, true, false, false, 2),
        (false, false, true, false, 2),
        (false, false, false, true, 3),
        (false, false, false, true, 2),
    ] {
        let (a, b) = tokio::net::UnixStream::pair().unwrap();
        let server = zbus::connection::Builder::unix_stream(a)
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p()
            .serve_at(
                "/org/freedesktop/DBus",
                Bus {
                    calls: AtomicUsize::new(0),
                    change: owner_change,
                },
            )
            .unwrap()
            .serve_at(ROOT, Manager)
            .unwrap()
            .serve_at("/org/freedesktop/NetworkManager/Devices/1", Wifi)
            .unwrap()
            .serve_at(
                "/org/freedesktop/NetworkManager/Devices/1",
                Wireless {
                    reads: AtomicUsize::new(0),
                    change: scan_change,
                    invalid_paths,
                    requested_at: AtomicU64::new(0),
                    mode,
                },
            )
            .unwrap()
            .serve_at(format!("{AP_PREFIX}1"), AccessPoint)
            .unwrap();
        let client = zbus::connection::Builder::unix_stream(b).p2p();
        let (server, client) = tokio::join!(server.build(), client.build());
        let _server = server.unwrap();
        let result = timeout(Duration::from_secs(2), probe_mode(&client.unwrap(), scan))
            .await
            .unwrap();
        if owner_change || scan_change || invalid_paths || (scan && mode == 3) {
            assert!(result.is_err());
        } else {
            let value = serde_json::to_value(result.unwrap()).unwrap();
            assert_eq!(value["networks"][0]["ssid"], "合成 <img src=x>");
            assert_eq!(value["networks"][0]["connected"], true);
            assert_eq!(value["scan_requested"], scan);
            assert_eq!(
                value["source"],
                if scan {
                    "station_scan"
                } else {
                    "networkmanager_cache"
                }
            );
            assert_eq!(value["hardware_mutations"], false);
            let encoded = value.to_string();
            assert!(!encoded.contains("private synthetic"));
            assert!(!encoded.contains("/org/freedesktop"));
        }
    }
}
fn signed_in(a: &mut Auth, key: &SigningKey) -> String {
    let c = a.login_challenge(key.verifying_key().to_bytes()).unwrap();
    a.login_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned()
}
fn approved(
    a: &mut Auth,
    owner: &str,
    key: &SigningKey,
    kind: rustsimhub_policy::Kind,
    scopes: &[Scope],
) {
    a.open_pairing(owner).unwrap();
    let c = a
        .pairing_challenge(key.verifying_key().to_bytes(), kind, scopes)
        .unwrap();
    let pairing = a
        .pairing_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap();
    a.approve(
        owner,
        &pairing,
        key.verifying_key().to_bytes(),
        kind,
        scopes,
    )
    .unwrap();
}
#[tokio::test]
async fn catalogue_needs_owner_or_approved_network_client_and_rechecks_after_read() {
    use rustsimhub_policy::Kind;
    let d = tempfile::tempdir().unwrap();
    let i = tempfile::tempdir().unwrap();
    use std::os::unix::fs::PermissionsExt;
    for directory in [d.path(), i.path()] {
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let store = Store::open(d.path()).unwrap();
    let handle = store.handle();
    let mut a = Auth::new(Identity::open(i.path()).unwrap(), handle).unwrap();
    let key = SigningKey::from_bytes(&[108; 32]);
    let challenge = a
        .bootstrap_challenge(key.verifying_key().to_bytes())
        .unwrap();
    a.bootstrap_finish(&challenge.id, &key.sign(&challenge.transcript).to_bytes())
        .unwrap();
    let token = signed_in(&mut a, &key);
    let tool = SigningKey::from_bytes(&[109; 32]);
    approved(
        &mut a,
        &token,
        &tool,
        Kind::Client,
        &[Scope::StatusRead, Scope::NetworkManage],
    );
    let delegated = signed_in(&mut a, &tool);
    let reader = SigningKey::from_bytes(&[110; 32]);
    approved(&mut a, &token, &reader, Kind::Client, &[Scope::StatusRead]);
    let reader = signed_in(&mut a, &reader);
    let nas = SigningKey::from_bytes(&[111; 32]);
    approved(
        &mut a,
        &token,
        &nas,
        Kind::Nas,
        &[Scope::StatusRead, Scope::NetworkManage],
    );
    let nas = signed_in(&mut a, &nas);
    let auth = Arc::new(Mutex::new(a));
    let entered = AtomicBool::new(false);
    // Missing network.manage, a NAS principal and an unknown bearer never reach the read.
    for refused in [reader, nas, "0".repeat(64)] {
        assert!(guarded(auth.clone(), refused, || async {
            entered.store(true, Ordering::SeqCst);
            Ok(empty(true))
        })
        .await
        .is_err());
        assert!(!entered.load(Ordering::SeqCst));
    }
    let value = guarded(auth.clone(), delegated.clone(), || async {
        Ok(empty(true))
    })
    .await
    .unwrap();
    assert_eq!(value["scan_requested"], false);
    // Revoking the tool while its read waits discards the answer.
    let revoker = auth.clone();
    let (owner_token, tool_key) = (token.clone(), tool.verifying_key().to_bytes());
    assert!(guarded(auth.clone(), delegated.clone(), || async {
        revoker
            .lock()
            .unwrap()
            .revoke(&owner_token, tool_key)
            .unwrap();
        Ok(empty(true))
    })
    .await
    .is_err());
    assert!(
        guarded(auth.clone(), delegated, || async { Ok(empty(true)) })
            .await
            .is_err()
    );
    let value = guarded(auth.clone(), token.clone(), || async { Ok(empty(true)) })
        .await
        .unwrap();
    assert_eq!(value["scan_requested"], false);
    let reset = auth.clone();
    assert!(guarded(auth, token, || async {
        // A Core identity restart invalidates all outstanding sessions while the read waits.
        *reset.lock().unwrap() =
            Auth::new(Identity::open(i.path()).unwrap(), store.handle()).unwrap();
        Ok(empty(true))
    })
    .await
    .is_err());
}
#[test]
fn first_setup_falls_back_to_the_recent_pre_ap_snapshot_only() {
    let n = network(&ap(b"home", 70, 0x100, 1), true).unwrap().unwrap();
    let mut full = empty(true);
    full.scan_cache_known = true;
    full.networks = vec![n];
    // Empty catalogues are never remembered.
    remember(empty(true), std::time::Instant::now());
    remember(full.clone(), std::time::Instant::now());
    // Outside first setup, or when the live cache has networks, the live answer wins.
    assert_eq!(before_setup_ap(empty(true), false).networks.len(), 0);
    assert_eq!(
        before_setup_ap(full.clone(), true).source,
        "networkmanager_cache"
    );
    // During first setup with an empty live cache: the snapshot, labelled, never "connected".
    let used = before_setup_ap(empty(true), true);
    assert_eq!(used.source, "before_setup_ap");
    assert_eq!(used.networks.len(), 1);
    assert!(!used.networks[0].connected);
    // A stale snapshot is not served.
    remember(
        full,
        std::time::Instant::now() - BEFORE_AP_MAX_AGE - Duration::from_secs(1),
    );
    assert_eq!(before_setup_ap(empty(true), true).networks.len(), 0);
}
#[test]
fn only_station_wifi_profiles_count_as_configured() {
    let s = |kind: &str, mode: Option<&str>| {
        let mut w = HashMap::new();
        if let Some(m) = mode {
            w.insert(
                "mode".to_owned(),
                OwnedValue::from(zbus::zvariant::Str::from(m)),
            );
        }
        HashMap::from([
            (
                "connection".to_owned(),
                HashMap::from([(
                    "type".to_owned(),
                    OwnedValue::from(zbus::zvariant::Str::from(kind)),
                )]),
            ),
            ("802-11-wireless".to_owned(), w),
        ])
    };
    assert!(station(&s("802-11-wireless", None)));
    assert!(station(&s("802-11-wireless", Some("infrastructure"))));
    assert!(!station(&s("802-11-wireless", Some("ap"))));
    assert!(!station(&s("802-3-ethernet", None)));
    assert!(!station(&s("gsm", None)));
}

#[test]
fn verified_root_scan_replaces_old_cache_even_when_the_scan_found_nothing() {
    use rustsimhub_setup_ap::nm::scan::{Choice, Security, Snapshot};
    let mut live = empty(true);
    live.networks.push(
        network(&ap(b"Old cache", 70, 0x100, 1), true)
            .unwrap()
            .unwrap(),
    );
    let mut scan = Snapshot {
        requested_uptime_ms: 1000,
        completed_uptime_ms: 1200,
        last_scan_uptime_ms: 1100,
        networks: vec![],
        omitted: 0,
        truncated: false,
    };
    let empty_scan = with_root_scan(live.clone(), Some(scan.clone()), 2200);
    assert!(empty_scan.networks.is_empty());
    assert_eq!(empty_scan.source, "before_setup_ap_scan");
    assert!(!empty_scan.scan_requested && !empty_scan.hardware_mutations);
    assert_eq!(empty_scan.snapshot_age_seconds, Some(1));
    scan.networks.push(Choice {
        ssid: "New scan".into(),
        strength: 81,
        frequency_mhz: 2412,
        security: Security::Wpa2Personal,
    });
    let fresh = with_root_scan(live.clone(), Some(scan.clone()), 2200);
    assert_eq!(fresh.networks[0].ssid, "New scan");
    assert!(fresh.networks[0].selectable);
    assert!(!fresh.networks[0].connected);
    assert_eq!(
        with_root_scan(live.clone(), Some(scan.clone()), 1199).source,
        "networkmanager_cache"
    );
    assert_eq!(
        with_root_scan(live, Some(scan.clone()), 3_601_201).source,
        "networkmanager_cache"
    );
    assert!(!with_root_scan(empty(false), Some(scan), 2200).wifi_enabled);
}
#[test]
fn unselectable_live_aps_do_not_hide_a_valid_pre_ap_station_snapshot() {
    let mut live = empty(true);
    live.networks.push(
        network(&ap(b"open-setup-ap", 90, 0, 0), false)
            .unwrap()
            .unwrap(),
    );
    let mut saved = empty(true);
    saved
        .networks
        .push(network(&ap(b"home", 70, 0x100, 1), false).unwrap().unwrap());
    let snapshot = Some((std::time::Instant::now(), saved.clone()));
    assert_eq!(
        with_pre_ap_snapshot(live.clone(), true, snapshot.clone()).networks[0].ssid,
        "home"
    );
    assert_eq!(
        with_pre_ap_snapshot(live.clone(), false, snapshot).source,
        "networkmanager_cache"
    );
    assert_eq!(
        with_pre_ap_snapshot(
            live.clone(),
            true,
            Some((
                std::time::Instant::now() - BEFORE_AP_MAX_AGE - Duration::from_secs(1),
                saved
            ))
        )
        .source,
        "networkmanager_cache"
    );
    assert_eq!(
        with_pre_ap_snapshot(live.clone(), true, Some((std::time::Instant::now(), live))).source,
        "networkmanager_cache"
    );
}
#[test]
fn first_setup_snapshot_is_labelled_and_available_for_the_current_hour_round() {
    let mut saved = empty(true);
    saved
        .networks
        .push(network(&ap(b"home", 70, 0x100, 1), false).unwrap().unwrap());
    let shown = with_pre_ap_snapshot(
        empty(true),
        true,
        Some((
            std::time::Instant::now() - Duration::from_secs(12 * 60),
            saved,
        )),
    );
    assert_eq!(shown.source, "before_setup_ap");
    assert!(shown
        .snapshot_age_seconds
        .is_some_and(|age| (12 * 60..13 * 60).contains(&age)));
    assert_eq!(shown.networks.len(), 1);
    assert!(!shown.scan_requested);
}
