// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::usb_share::dispatch_with;
use rustsimhub_wire::{UsbShareDns, UsbShareExpected};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
};

#[tokio::test]
async fn usb_share_rechecks_owner_and_releases_the_auth_lock_during_dhcp_restart() {
    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let fresh = || Auth::new(Identity::open(i.path()).unwrap(), store.handle()).unwrap();
    let mut unlocked = fresh();
    let owner = SigningKey::from_bytes(&[182; 32]);
    let key = owner.verifying_key().to_bytes();
    let claim = unlocked.bootstrap_challenge(key).unwrap();
    unlocked
        .bootstrap_finish(&claim.id, &owner.sign(&claim.transcript).to_bytes())
        .unwrap();
    let login = unlocked.login_challenge(key).unwrap();
    let token = unlocked
        .login_finish(&login.id, &owner.sign(&login.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned();
    let auth = Arc::new(Mutex::new(unlocked));
    let submit = |token: String, expected| AuthCommand::UsbShareSet {
        token,
        enabled: true,
        dns: UsbShareDns::from_name("custom:192.168.50.1,-,2001:db8::1,-").unwrap(),
        expected,
    };
    let expected = Some(UsbShareExpected {
        apply_unconfirmed: false,
        enabled: false,
        dns: UsbShareDns::Quad9,
    });
    assert!(
        dispatch_with(&auth, submit("f".repeat(64), expected), || panic!(
            "unauthorized IPC"
        ))
        .is_err()
    );
    assert!(dispatch_with(&auth, submit(token.clone(), None), || panic!(
        "missing prior state"
    ))
    .is_err());
    let (mut server, client) = UnixStream::pair().unwrap();
    let guard = auth.clone();
    let worker = std::thread::spawn(move || {
        let mut request = String::new();
        BufReader::new(&server).read_line(&mut request).unwrap();
        assert_eq!(request, "U 0 quad9 1 custom:192.168.50.1,-,2001:db8::1,-\n");
        let start = std::time::Instant::now();
        while guard.try_lock().is_err() {
            assert!(start.elapsed() < std::time::Duration::from_secs(1));
            std::thread::yield_now();
        }
        server.write_all(br#"{"enabled":true}"#).unwrap();
    });
    let reply = dispatch_with(&auth, submit(token.clone(), expected), || Ok(client)).unwrap();
    assert_eq!(reply["enabled"], true);
    worker.join().unwrap();

    let (mut server, client) = UnixStream::pair().unwrap();
    let result = dispatch_with(&auth, submit(token, expected), || {
        *auth.lock().unwrap() = fresh();
        Ok(client)
    });
    assert!(result.is_err());
    let mut bytes = Vec::new();
    server.read_to_end(&mut bytes).unwrap();
    assert!(bytes.is_empty(), "no IPC after session invalidation");
}

#[test]
fn usb_share_wire_rejects_unusable_dns_before_privileged_ipc() {
    let read = |dns: serde_json::Value| {
        serde_json::from_value::<AuthCommand>(serde_json::json!({
            "op":"usb_share_set","enabled":true,"token":"a".repeat(64),
            "expected":{"enabled":false,"dns":"quad9"},"dns":dns
        }))
    };
    for dns in [
        serde_json::json!("quad9"),
        serde_json::json!("cloudflare"),
        serde_json::json!({"custom":{"primary":"192.168.1.1","primary6":"2001:db8::5"}}),
    ] {
        assert!(read(dns).is_ok());
    }
    for dns in [
        serde_json::json!("custom:8.8.8.8,-,-,-"),
        serde_json::json!({"custom":{"primary":"10.55.0.1"}}),
        serde_json::json!({"custom":{"primary":"192.168.1.1","domain":"host"}}),
        serde_json::json!({"custom":{"primary":"192.168.1.1","primary6":"fe80::1"}}),
        serde_json::json!({"custom":{"primary":"192.168.1.1\n1 quad9"}}),
        serde_json::json!({"custom":{"primary":"192.168.1.1","secondary6":"2001:db8::1"}}),
    ] {
        assert!(read(dns).is_err());
    }
}
