// SPDX-License-Identifier: AGPL-3.0-only
//! Real NetworkManager keyfile persistence behind the namespace-only test helper.
use super::*;
use std::{fs, os::unix::fs::PermissionsExt, path::Path};

const SAVED: &str = "11111111-1111-4111-8111-111111111111";
const HALF: &str = "22222222-2222-4222-8222-222222222222";
const DIRECTORY: &str = "/etc/NetworkManager/system-connections";

async fn manager() -> NetworkManager {
    let bus = zbus::connection::Builder::address("unix:path=/run/rsh-wifi.bus")
        .unwrap()
        .build()
        .await
        .unwrap();
    NetworkManager::new(bus)
}

fn check_files(password: &str, half: bool) {
    let mut files = fs::read_dir(DIRECTORY)
        .unwrap()
        .map(|entry| {
            let file = entry.unwrap();
            assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
            let profile = zeroize::Zeroizing::new(fs::read_to_string(file.path()).unwrap());
            assert!(profile
                .lines()
                .any(|v| v.strip_prefix("psk=") == Some(password)));
            profile
                .lines()
                .find_map(|v| v.strip_prefix("uuid="))
                .unwrap()
                .to_owned()
        })
        .collect::<Vec<_>>();
    files.sort();
    assert_eq!(files, if half { vec![SAVED, HALF] } else { vec![SAVED] });
}

#[tokio::test]
#[ignore = "Requires private user/network namespaces, bubblewrap, dbus-daemon and NetworkManager"]
async fn station_commit_real_nm_restart() {
    let exe = std::env::current_exe().unwrap();
    if exe != Path::new("/rsh-wifi-check") {
        assert!(std::process::Command::new("python3")
            .arg("-I")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tools/test-wifi-priority-isolated.py"
            ))
            .arg("--station-commit")
            .arg(exe)
            .status()
            .unwrap()
            .success());
        return;
    }
    assert_eq!(fs::read_to_string("/run/rsh-wifi-lab").unwrap(), "isolated");
    assert!(!Path::new("/run/dbus/system_bus_socket").exists());
    let phase = std::env::var("RSH_STATION_PHASE").unwrap();
    let mut station = station_credentials();
    let ap = Credentials::generate().unwrap();
    station.uuid = SAVED.into();
    crate::executor::restart_profile_journal(&phase, manager().await, &ap, &station).await;
    match phase.as_str() {
        "write" => {
            let mut nm = manager().await;
            nm.owner = Some(nm.current_owner().await.unwrap());
            assert!(nm.connections().await.unwrap().is_empty());
            let settings = nm
                .proxy(
                    "/org/freedesktop/NetworkManager/Settings",
                    "org.freedesktop.NetworkManager.Settings",
                )
                .await
                .unwrap();
            for id in [SAVED, HALF] {
                station.uuid = id.into();
                // No radio or activation. Use a real unsaved connection as the
                // input to the same two Update2 writes used after a dry run.
                let p: OwnedObjectPath = settings
                    .call(
                        "AddConnectionUnsaved",
                        &(station::settings(&station).unwrap(),),
                    )
                    .await
                    .unwrap();
                nm.write_station_profile(&p, &station, false).await.unwrap();
                let dormant = nm.get_settings(&p).await.unwrap();
                assert!(!station::autoconnect(&dormant["connection"]).unwrap());
                if id == SAVED {
                    nm.write_station_profile(&p, &station, true).await.unwrap();
                }
            }
            check_files(&station.passphrase, true);
        }
        "restart" | "verify" => {
            check_files(&station.passphrase, phase == "restart");
            let expected = |id| {
                Some(crate::station_trial::station_identity(
                    id,
                    station.ssid.as_bytes(),
                ))
            };
            assert!(manager()
                .await
                .settled_after_restart(&ap, Some(SAVED), expected(SAVED))
                .await
                .unwrap());
            assert!(!manager()
                .await
                .settled_after_restart(&ap, Some(HALF), expected(HALF))
                .await
                .unwrap());
            check_files(&station.passphrase, false);
        }
        _ => panic!("unexpected isolated test phase"),
    }
    fs::write("/run/rsh-wifi-ok", phase).unwrap();
}
