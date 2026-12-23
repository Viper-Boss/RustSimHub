// SPDX-License-Identifier: AGPL-3.0-only
//! Real D-Bus signals into the real NM backend: why a station attempt failed.
use super::*;
use crate::channel::station::Failure;
use crate::station_trial::{StationNetwork, TrialOutcome};
use std::time::{Duration, Instant};

struct Allowed;
impl crate::transaction::Gate for Allowed {
    async fn check(&self) -> Result<()> {
        Ok(())
    }
}
struct Isolation;
impl crate::station_trial::TrialGuard for Isolation {
    async fn verify_trial(&self) -> Result<()> {
        Ok(())
    }
}
async fn emit(server: &zbus::Connection, path: &str, change: (u32, u32, u32)) {
    server
        .emit_signal(None::<&str>, path, DEVICE, "StateChanged", &change)
        .await
        .unwrap();
}
fn stuck(state: u32) -> Shared {
    Arc::new(Mutex::new(Model {
        station_state: Some(state),
        ..Default::default()
    }))
}
#[tokio::test]
async fn nm_failure_ends_the_attempt_at_once_with_its_reason_and_restores_the_ap() {
    for (reason, expected) in [
        (7, Some(Failure::WrongPassword)),
        (53, Some(Failure::NetworkNotFound)),
        (5, Some(Failure::NoAddress)),
        (17, Some(Failure::NoAddress)),
        (11, Some(Failure::TimedOut)),
        (36, None), // device removed: ends the attempt, but nothing to tell about the network
    ] {
        let m = stuck(50);
        let (server, mut nm, ap) = prepared_station_fixture(m.clone()).await;
        let c = station_credentials();
        let (_stop, rx) = tokio::sync::watch::channel(false);
        let mut trial = nm.station_trial(&ap).unwrap();
        let started = Instant::now();
        let fail = async {
            while !m.lock().unwrap().events.contains(&"station-activate") {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            emit(&server, WIFI, (50, 40, 0)).await;
            emit(&server, WIFI, (120, 60, reason)).await;
            // NM leaves FAILED immediately and clears the reason.
            emit(&server, WIFI, (30, 120, 0)).await;
        };
        let (outcome, ()) = tokio::join!(
            crate::station_trial::run(
                &mut trial,
                &Isolation,
                &Allowed,
                &c,
                Duration::from_secs(40),
                rx
            ),
            fail
        );
        assert_eq!(outcome.unwrap(), TrialOutcome::FailedAndRestored);
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(trial.failure(), expected);
        assert!(nm.ready(&ap).await.unwrap());
        let m = m.lock().unwrap();
        assert!(m.station_profile.is_none() && !m.station_cp && m.cp);
    }
}
#[tokio::test]
async fn an_exhausted_window_reports_how_far_the_attempt_got() {
    for (state, expected) in [
        (50, Some(Failure::TimedOut)),
        (60, Some(Failure::WrongPassword)),
        (70, Some(Failure::NoAddress)),
        (30, None),
    ] {
        let m = stuck(state);
        let (_server, mut nm, ap) = prepared_station_fixture(m).await;
        let c = station_credentials();
        let (_stop, rx) = tokio::sync::watch::channel(false);
        let mut trial = nm.station_trial(&ap).unwrap();
        let outcome = crate::station_trial::run(
            &mut trial,
            &Isolation,
            &Allowed,
            &c,
            Duration::from_millis(900),
            rx,
        )
        .await;
        assert_eq!(outcome.unwrap(), TrialOutcome::FailedAndRestored);
        assert_eq!(trial.failure(), expected, "state {state}");
    }
}
#[tokio::test]
async fn other_devices_other_states_and_earlier_changes_are_not_a_station_failure() {
    let m = Arc::new(Mutex::new(Model::default()));
    let (server, mut nm, ap) = prepared_station_fixture(m).await;
    let c = station_credentials();
    // Before this attempt: must not be attributed to it.
    emit(&server, WIFI, (120, 60, 7)).await;
    assert!(nm.ready(&ap).await.unwrap());
    let mut trial = nm.station_trial(&ap).unwrap();
    trial.begin(&c).await.unwrap();
    emit(
        &server,
        "/org/freedesktop/NetworkManager/Devices/9",
        (120, 60, 7),
    )
    .await;
    emit(&server, WIFI, (60, 50, 8)).await;
    emit(&server, WIFI, (100, 90, 0)).await;
    assert!(trial.usable(&c).await.unwrap());
    assert_eq!(trial.failure(), None);
    trial.restore_ap(&c).await.unwrap();
}
#[tokio::test]
async fn an_address_in_the_hotspot_subnet_is_named_as_a_conflict() {
    let m = Arc::new(Mutex::new(Model {
        invalid_station_ip: true,
        ..Default::default()
    }));
    let (_server, mut nm, ap) = prepared_station_fixture(m).await;
    let c = station_credentials();
    let mut trial = nm.station_trial(&ap).unwrap();
    trial.begin(&c).await.unwrap();
    assert!(trial.usable(&c).await.is_err());
    trial.restore_ap(&c).await.unwrap();
    assert_eq!(trial.failure(), Some(Failure::SubnetConflict));
}
