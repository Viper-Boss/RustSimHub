// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use std::{fs, os::unix::fs::PermissionsExt};

#[tokio::test]
async fn local_owner_can_stop_a_timer_without_any_root_or_query_provider() {
    let state = directory();
    let identity = directory();
    let store = Store::open(state.path()).unwrap();
    let mut auth = Auth::open(identity.path(), store.handle()).unwrap();
    let owner = SigningKey::from_bytes(&[61; 32]);
    let key = owner.verifying_key().to_bytes();
    let c = auth.bootstrap_challenge(key).unwrap();
    auth.bootstrap_finish(&c.id, &owner.sign(&c.transcript).to_bytes())
        .unwrap();
    let c = auth.login_challenge(key).unwrap();
    let token = auth
        .login_finish(&c.id, &owner.sign(&c.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned();
    let instance = auth.observer_instance();
    let auth = Arc::new(Mutex::new(auth));
    let providers = Providers {
        local_participation: Some(Arc::new(Mutex::new(
            crate::nkn_product::participation::Service::new(Some(state.path())),
        ))),
        ..Default::default()
    };
    let call = |command| round_trip_with_providers(command, auth.clone(), providers.clone());
    let status = || AuthCommand::UsageParticipationStatus {
        token: token.clone(),
    };
    let id = |n| format!("{n:08x}-1111-4111-8111-111111111111");
    let edit = |n: u32, enabled: bool, generation: u64| AuthCommand::UsageParticipationSet {
        token: token.clone(),
        enabled,
        disclosure_version: enabled.then_some(1),
        expected_generation: generation.to_string(),
        expected_core_instance: instance.clone(),
        request_id: id(n),
    };
    let path = state.path().join("usage-checkin-control");
    let stop = path.join("disabled");
    assert_eq!(call(status()).await["record_exists"], false);
    assert_eq!(call(edit(1, false, 1)).await["error"], "denied");
    assert!(!path.exists());
    assert_eq!(
        call(AuthCommand::NknStatus {
            token: token.clone()
        })
        .await["error"],
        "denied"
    );
    let first = call(edit(1, false, 0)).await;
    assert_eq!(first["generation"], "1");
    let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(state.path()), 0o700);
    assert_eq!(mode(&path), 0o711);
    assert_eq!(mode(&stop), 0o600);
    assert!(fs::read(&stop).unwrap().is_empty());
    assert_eq!(fs::read_dir(&path).unwrap().count(), 1);
    let second = call(edit(2, true, 1)).await;
    assert_eq!(second["generation"], "2");
    assert!(!stop.exists());
    assert_eq!(call(edit(1, false, 0)).await, first);
    assert_eq!(call(edit(3, false, 1)).await["error"], "denied");
    assert!(!stop.exists());
    // A failed newer change may already have closed the helper. The last
    // known-good receipt cannot clear that stop marker on retry.
    fs::write(&stop, []).unwrap();
    fs::set_permissions(&stop, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(call(edit(2, true, 1)).await, second);
    assert!(stop.exists());
    assert_eq!(call(edit(3, false, 2)).await["generation"], "3");
    assert_eq!(call(edit(2, true, 1)).await, second);
    assert_eq!(
        call(AuthCommand::UsageParticipationRequest {
            token: token.clone(),
            request_id: id(2)
        })
        .await,
        second
    );
    assert!(stop.exists());
    // A foreign marker must never be followed, cleared or acknowledged.
    fs::remove_file(&stop).unwrap();
    let target = state.path().join("unrelated");
    fs::write(&target, b"preserve").unwrap();
    std::os::unix::fs::symlink(&target, &stop).unwrap();
    assert_eq!(call(edit(4, true, 3)).await["error"], "denied");
    assert_eq!(call(status()).await["generation"], "3");
    assert_eq!(fs::read(target).unwrap(), b"preserve");
    assert!(stop.is_symlink());
}
