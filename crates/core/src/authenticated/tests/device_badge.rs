// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use rustsimhub_wire::DeviceBadge;
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
};

fn login(a: &mut Auth, key: &SigningKey) -> String {
    let c = a.login_challenge(key.verifying_key().to_bytes()).unwrap();
    a.login_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned()
}
pub(super) fn session(store: &Store, path: &std::path::Path) -> (Arc<Mutex<Auth>>, String, String) {
    let mut a = Auth::new(Identity::open(path).unwrap(), store.handle()).unwrap();
    let owner = SigningKey::from_bytes(&[11; 32]);
    let c = a
        .bootstrap_challenge(owner.verifying_key().to_bytes())
        .unwrap();
    a.bootstrap_finish(&c.id, &owner.sign(&c.transcript).to_bytes())
        .unwrap();
    let token = login(&mut a, &owner);
    let client = SigningKey::from_bytes(&[12; 32]);
    let key = client.verifying_key().to_bytes();
    let kind = rustsimhub_policy::Kind::Client;
    let scopes = [Scope::StatusRead];
    a.open_pairing(&token).unwrap();
    let c = a.pairing_challenge(key, kind, &scopes).unwrap();
    let id = a
        .pairing_finish(&c.id, &client.sign(&c.transcript).to_bytes())
        .unwrap();
    a.approve(&token, &id, key, kind, &scopes).unwrap();
    let reader = login(&mut a, &client);
    (Arc::new(Mutex::new(a)), token, reader)
}
fn read(token: &str) -> AuthCommand {
    AuthCommand::DeviceBadgeStatus {
        token: token.into(),
    }
}
fn set(token: &str, revision: &str, name: &str) -> AuthCommand {
    AuthCommand::SetDeviceBadge {
        token: token.into(),
        revision: revision.into(),
        badge: DeviceBadge {
            name: name.into(),
            color: if name.is_empty() { "auto" } else { "sky" }.into(),
        },
    }
}

#[tokio::test]
async fn device_badge_is_private_bound_to_the_stick_and_fenced_across_browsers() {
    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let (auth, token, reader) = session(&store, i.path());
    let providers = Providers {
        device_badge_dir: Some(d.path().to_owned()),
        ..Default::default()
    };
    let call = |command| round_trip_with_providers(command, auth.clone(), providers.clone());
    let path = d.path().join("device-badge.json");
    let empty = "0".repeat(32);
    assert_eq!(
        round_trip(read(&token), auth.clone()).await["error"],
        "denied"
    );
    for other in [&reader, &"0".repeat(64)] {
        assert_eq!(call(read(other)).await["error"], "denied");
        assert_eq!(call(set(other, &empty, "Denied")).await["error"], "denied");
    }
    assert_eq!(
        call(read(&token)).await["badge"],
        json!({"name":"","color":"auto"})
    );
    assert!(!path.exists());
    let lock = rustsimhub_auth::lock_private_directory(d.path()).unwrap();
    assert_eq!(call(set(&token, &empty, "Busy")).await["error"], "busy");
    assert_eq!(
        call(set(&reader, &empty, "Denied")).await["error"],
        "denied"
    );
    assert_eq!(call(read(&"0".repeat(64))).await["error"], "denied");
    drop(lock);
    assert!(!path.exists());
    let saved = call(set(&token, &empty, "书房 A")).await;
    assert_eq!(saved["outcome"], "saved");
    assert!(saved.get("device").is_none());
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let rev = saved["revision"].as_str().unwrap();
    assert_ne!(rev, empty);
    let bytes = fs::read(&path).unwrap();
    assert_eq!(
        call(set(&token, rev, "书房 A")).await["outcome"],
        "unchanged"
    );
    assert_eq!(call(set(&token, &empty, "冲突")).await["outcome"], "stale");
    assert_eq!(call(read(&token)).await["badge"], saved["badge"]);
    assert_eq!(bytes, fs::read(&path).unwrap());
    let other_dir = directory();
    let other_identity = directory();
    let other_store = Store::open(other_dir.path()).unwrap();
    let (other, other_token, _) = session(&other_store, other_identity.path());
    let new_device = round_trip_with_providers(read(&other_token), other, providers.clone()).await;
    assert_eq!(new_device["badge"]["name"], "");
    assert_eq!(bytes, fs::read(&path).unwrap());
    let pending = path.with_extension("pending");
    fs::create_dir(&pending).unwrap();
    assert!(call(set(&token, rev, "Failure"))
        .await
        .get("error")
        .is_some());
    fs::remove_dir(&pending).unwrap();
    assert_eq!(call(read(&token)).await["badge"], saved["badge"]);
    let reset = call(set(&token, rev, "")).await;
    assert_eq!(reset["outcome"], "saved");
    assert_ne!(reset["revision"], empty);
    assert_eq!(call(read(&token)).await["badge"]["name"], "");
    assert_eq!(call(set(&token, &empty, "Old")).await["outcome"], "stale");
    fs::write(&path, b"{").unwrap();
    assert!(call(read(&token)).await.get("error").is_some());
    assert!(call(set(&token, &empty, "Old"))
        .await
        .get("error")
        .is_some());
    assert_eq!(fs::read(&path).unwrap(), b"{");
    fs::remove_file(&path).unwrap();
    symlink(&pending, &path).unwrap();
    assert!(call(set(&token, &empty, "Old"))
        .await
        .get("error")
        .is_some());
    assert!(!pending.exists());
}

#[test]
fn device_badge_rejects_arbitrary_fields_and_invisible_or_oversize_names() {
    let valid = |name: &str, color: &str, rev: &str| {
        let body = json!({"protocol":2,"id":"badge","command":{"op":"set_device_badge",
            "token":"a".repeat(64),"revision":rev, "badge":{"name":name,"color":color}}});
        rustsimhub_wire::parse_auth_request(&serde_json::to_vec(&body).unwrap()).is_ok()
    };
    let rev = "a".repeat(32);
    assert!(valid("España 2", "teal", &rev));
    assert!(valid("", "auto", &rev));
    for name in [
        " ",
        " Test",
        "--",
        "abc\n",
        "X\u{202e}Y",
        "<img>",
        "12345678901234567",
    ] {
        assert!(!valid(name, "sky", &rev));
    }
    assert!(!valid("test", "red; display:none", &rev));
    assert!(!valid("test", "auto", &rev));
    assert!(!valid("test", "sky", "1"));
    assert!(!valid("", "sky", &rev));
    assert!(serde_json::from_value::<DeviceBadge>(
        json!({"name":"x","color":"sky","path":"unexpected"})
    )
    .is_err());
}
