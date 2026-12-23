// SPDX-License-Identifier: AGPL-3.0-only
//! What a new boot finds in NetworkManager after a hotspot session lost power.
use super::*;

const COMMIT: &str = "33333333-3333-4333-8333-333333333333";
fn left(autoconnect: Option<bool>, model: Model) -> Shared {
    let mut connection = Properties::from([
        ("type".into(), string("802-11-wireless")),
        ("uuid".into(), string(COMMIT)),
        ("interface-name".into(), string(INTERFACE)),
    ]);
    if let Some(v) = autoconnect {
        connection.insert("autoconnect".into(), v.into());
    }
    Arc::new(Mutex::new(Model {
        station_profile: Some(HashMap::from([("connection".into(), connection)])),
        saved: true,
        ..model
    }))
}
async fn settled(m: &Shared, commit: Option<&str>) -> Result<bool> {
    let (_server, mut nm) = fixture(m.clone()).await;
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        nm.settled_after_restart(&Credentials::generate().unwrap(), commit),
    )
    .await
    .expect("the backend must refuse, not hang")
}
#[tokio::test]
async fn nothing_left_is_proven_without_any_write_and_saved_networks_are_kept() {
    let m = Arc::new(Mutex::new(Model {
        home: true,
        home_active: true,
        other: true,
        ..Default::default()
    }));
    assert_eq!(settled(&m, None).await, Ok(false));
    assert_eq!(settled(&m, Some(COMMIT)).await, Ok(false));
    assert!(m.lock().unwrap().events.is_empty());
}
#[tokio::test]
async fn a_checkpoint_or_the_hotspot_profile_leaves_the_session_unknown() {
    let m = Arc::new(Mutex::new(Model {
        foreign_checkpoint: true,
        ..Default::default()
    }));
    assert_eq!(settled(&m, None).await, Err(Error::Busy));
    let m = Arc::new(Mutex::new(Model::default()));
    let (_server, mut nm) = fixture(m.clone()).await;
    let ap = Credentials::generate().unwrap();
    m.lock().unwrap().profile = Some(settings(&ap).unwrap());
    assert_eq!(
        nm.settled_after_restart(&ap, None).await,
        Err(Error::Changed)
    );
    assert!(m.lock().unwrap().events.is_empty());
}
#[tokio::test]
async fn only_the_exact_enabled_profile_counts_as_saved() {
    // NM leaves autoconnect out of its answer when it is enabled.
    for enabled in [Some(true), None] {
        let m = left(enabled, Model::default());
        assert_eq!(settled(&m, Some(COMMIT)).await, Ok(true));
        assert!(m.lock().unwrap().station_profile.is_some());
        assert!(m.lock().unwrap().events.is_empty());
    }
    let m = left(Some(true), Model::default());
    m.lock().unwrap().unsaved_after_save = true;
    assert_eq!(settled(&m, Some(COMMIT)).await, Err(Error::Changed));
}
#[tokio::test]
async fn a_half_saved_profile_is_removed_alone_and_never_while_in_use_or_unasked() {
    let m = left(
        Some(false),
        Model {
            home: true,
            home_active: true,
            ..Default::default()
        },
    );
    assert_eq!(settled(&m, None).await, Ok(false));
    assert!(m.lock().unwrap().station_profile.is_some());
    assert_eq!(settled(&m, Some(COMMIT)).await, Ok(false));
    assert_eq!(m.lock().unwrap().events, ["station-delete"]);
    assert!(m.lock().unwrap().home);

    let m = left(
        Some(false),
        Model {
            station_active: true,
            ..Default::default()
        },
    );
    assert_eq!(settled(&m, Some(COMMIT)).await, Err(Error::Busy));
    assert!(m.lock().unwrap().events.is_empty());
}
