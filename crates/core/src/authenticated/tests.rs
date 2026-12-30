// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use ed25519_dalek::{Signer, SigningKey};
mod a3_sms_views;
mod device_badge;
mod legacy_binding;
mod recovery_grants;
mod sim_records;
mod usage_participation;
mod usb_share;

#[tokio::test]
async fn update_preview_requires_current_owner_even_with_delegated_update_scope() {
    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let mut auth = Auth::new(Identity::open(i.path()).unwrap(), store.handle()).unwrap();
    let owner = SigningKey::from_bytes(&[111; 32]);
    let owner_key = owner.verifying_key().to_bytes();
    let claim = auth.bootstrap_challenge(owner_key).unwrap();
    auth.bootstrap_finish(&claim.id, &owner.sign(&claim.transcript).to_bytes())
        .unwrap();
    let login = auth.login_challenge(owner_key).unwrap();
    let owner_token = auth
        .login_finish(&login.id, &owner.sign(&login.transcript).to_bytes())
        .unwrap();

    let client = SigningKey::from_bytes(&[112; 32]);
    let client_key = client.verifying_key().to_bytes();
    let kind = rustsimhub_policy::Kind::Client;
    let scopes = [Scope::UpdateManage];
    auth.open_pairing(owner_token.expose()).unwrap();
    let pair = auth.pairing_challenge(client_key, kind, &scopes).unwrap();
    let id = auth
        .pairing_finish(&pair.id, &client.sign(&pair.transcript).to_bytes())
        .unwrap();
    auth.approve(owner_token.expose(), &id, client_key, kind, &scopes)
        .unwrap();
    let login = auth.login_challenge(client_key).unwrap();
    let client_token = auth
        .login_finish(&login.id, &client.sign(&login.transcript).to_bytes())
        .unwrap();
    let auth = Arc::new(Mutex::new(auth));
    for (token, allowed) in [
        (owner_token.expose(), true),
        (client_token.expose(), false),
        (&"0".repeat(64), false),
    ] {
        let result = round_trip(
            AuthCommand::AuthorizeUpdatePreview {
                token: token.into(),
            },
            auth.clone(),
        )
        .await;
        if allowed {
            assert_eq!(result, json!({"update_preview_authorized":true}));
        } else {
            assert_eq!(result["error"], "denied");
        }
        let deletion = round_trip_with_providers(
            AuthCommand::DeleteUpdateBackup {
                token: token.into(),
                backup: rustsimhub_wire::UpdateBackup {
                    epoch: 1,
                    manifest_sha256: "a".repeat(64),
                },
            },
            auth.clone(),
            Providers {
                update_upload: Some(Arc::new(crate::update_upload::Inbox::new(d.path()))),
                ..Providers::default()
            },
        )
        .await;
        assert_eq!(
            deletion["error"],
            if allowed {
                "inbox_unavailable"
            } else {
                "denied"
            }
        );
    }
    assert!(!d.path().join(rustsimhub_wire::UPDATE_INBOX_NAME).exists());
}

#[tokio::test]
async fn console_distinguishes_auth_contention_from_a_rejected_session() {
    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let auth = Arc::new(Mutex::new(
        Auth::new(Identity::open(i.path()).unwrap(), store.handle()).unwrap(),
    ));
    let (held, ready) = std::sync::mpsc::sync_channel(0);
    let (release, released) = std::sync::mpsc::channel();
    let thread = {
        let auth = Arc::clone(&auth);
        std::thread::spawn(move || {
            let _guard = auth.lock().unwrap();
            held.send(()).unwrap();
            released.recv().unwrap();
        })
    };
    ready.recv().unwrap();
    let commands = || {
        let token = "0".repeat(64);
        [
            AuthCommand::Health {
                token: token.clone(),
            },
            AuthCommand::AuthorizeUpdatePreview {
                token: token.clone(),
            },
            AuthCommand::CallHistoryStatus {
                token: token.clone(),
            },
            AuthCommand::CallNumbers {
                token: token.clone(),
                db_epoch: "11111111-1111-4111-8111-111111111111".into(),
                records: vec![rustsimhub_domain::CallReference {
                    id: "11111111-1111-4111-8111-111111111111".into(),
                    line: rustsimhub_domain::LineEpoch(1),
                }],
            },
            AuthCommand::DeleteCallHistory {
                token: token.clone(),
                call_ids: vec!["11111111-1111-4111-8111-111111111111".into()],
            },
            AuthCommand::ForwardingRequest {
                token,
                request_id: "11111111-1111-4111-8111-111111111111".into(),
            },
        ]
    };
    let forwarding = crate::forwarding::Controller::new(d.path(), store.handle());
    for command in commands() {
        let result = round_trip_with_providers(
            command,
            Arc::clone(&auth),
            Providers {
                forwarding: Some(forwarding.clone()),
                ..Providers::default()
            },
        )
        .await;
        assert_eq!(result["error"], "busy");
    }
    release.send(()).unwrap();
    thread.join().unwrap();
    for command in commands() {
        let result = round_trip_with_providers(
            command,
            Arc::clone(&auth),
            Providers {
                forwarding: Some(forwarding.clone()),
                ..Providers::default()
            },
        )
        .await;
        assert_eq!(result["error"], "denied");
    }
}

#[tokio::test]
async fn setup_ap_real_ipc_is_disabled_without_explicit_local_mode_even_for_owner() {
    let d = directory();
    let i = directory();
    let s = Store::open(d.path()).unwrap();
    let mut a = Auth::new(Identity::open(i.path()).unwrap(), s.handle()).unwrap();
    let k = SigningKey::from_bytes(&[113; 32]);
    let c = a.bootstrap_challenge(k.verifying_key().to_bytes()).unwrap();
    a.bootstrap_finish(&c.id, &k.sign(&c.transcript).to_bytes())
        .unwrap();
    let c = a.login_challenge(k.verifying_key().to_bytes()).unwrap();
    let auth = Arc::new(Mutex::new(a));
    let login = round_trip(
        AuthCommand::Authenticate {
            challenge_id: c.id,
            signature: k.sign(&c.transcript).to_bytes().to_vec(),
        },
        auth.clone(),
    )
    .await;
    assert_eq!(login["expires_in_seconds"], 86_400);
    let token = login["token"].as_str().unwrap().to_owned();
    let disabled = round_trip(
        AuthCommand::SetupApStatus {
            token: token.clone(),
        },
        auth.clone(),
    )
    .await;
    assert_eq!(disabled["available"], false);
    assert_eq!(disabled["state"], "disabled");
    for command in [
        AuthCommand::SetupApScanBegin {
            token: token.clone(),
            operation_id: "11111111-1111-4111-8111-111111111111".into(),
            scan_id: "22222222-2222-4222-8222-222222222222".into(),
        },
        AuthCommand::SetupApScanStatus {
            token: token.clone(),
            operation_id: "11111111-1111-4111-8111-111111111111".into(),
            scan_id: "22222222-2222-4222-8222-222222222222".into(),
        },
        AuthCommand::SetupApScanCancel {
            token: token.clone(),
            operation_id: "11111111-1111-4111-8111-111111111111".into(),
            scan_id: "22222222-2222-4222-8222-222222222222".into(),
        },
    ] {
        assert!(round_trip(command, auth.clone())
            .await
            .get("error")
            .is_some());
    }
    let denied = round_trip(
        AuthCommand::SetupApStart {
            token,
            idempotency_key: "no-mode".into(),
        },
        auth.clone(),
    )
    .await;
    assert!(denied.get("error").is_some());
    assert!(round_trip(
        AuthCommand::SetupApStatus {
            token: "0".repeat(64)
        },
        auth
    )
    .await
    .get("error")
    .is_some());
}

#[tokio::test]
async fn hidden_usb_wifi_real_ipc_advertises_disabled_and_never_bypasses_the_mode_gate() {
    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let mut auth = Auth::new(Identity::open(i.path()).unwrap(), store.handle()).unwrap();
    let key = SigningKey::from_bytes(&[196; 32]);
    let c = auth
        .bootstrap_challenge(key.verifying_key().to_bytes())
        .unwrap();
    auth.bootstrap_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap();
    let c = auth
        .login_challenge(key.verifying_key().to_bytes())
        .unwrap();
    let token = auth
        .login_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned();
    let auth = Arc::new(Mutex::new(auth));
    let health = round_trip(
        AuthCommand::Health {
            token: token.clone(),
        },
        auth.clone(),
    )
    .await;
    assert_eq!(health["wifi_provisioning_api"], false);
    assert_eq!(health["wifi_hidden_provisioning_api"], false);
    for token in [token, "0".repeat(64)] {
        let r = round_trip(
            AuthCommand::WifiBeginHidden {
                token,
                idempotency_key: "usb-hidden-disabled".into(),
                ssid: "synthetic".into(),
                passphrase: "synthetic-pass".into(),
            },
            auth.clone(),
        )
        .await;
        assert_eq!(r["error"], "denied");
        assert!(r.get("trial_id").is_none());
    }
}
#[tokio::test]
async fn wifi_catalogue_rejects_unsigned_session_through_real_ipc_before_bus_access() {
    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let auth = Arc::new(Mutex::new(
        Auth::new(Identity::open(i.path()).unwrap(), store.handle()).unwrap(),
    ));
    for command in [
        AuthCommand::WifiNetworks {
            token: "0".repeat(64),
        },
        AuthCommand::WifiScan {
            token: "0".repeat(64),
        },
        AuthCommand::WifiProfiles {
            token: "0".repeat(64),
        },
        AuthCommand::SetWifiPreference {
            token: "0".repeat(64),
            profile_id: "1".repeat(64),
            revision: "b".repeat(64),
            preference: rustsimhub_wire::WifiPreference::Preferred,
        },
        AuthCommand::WifiConnectStatus {
            token: "0".repeat(64),
            idempotency_key: "synthetic-request".into(),
        },
    ] {
        assert!(round_trip(command, auth.clone())
            .await
            .get("error")
            .is_some());
    }
}

#[tokio::test]
async fn signed_session_continuation_round_trip_rotates_with_existing_overlap() {
    let d = directory();
    let i = directory();
    let s = Store::open(d.path()).unwrap();
    let mut a = Auth::new(Identity::open(i.path()).unwrap(), s.handle()).unwrap();
    let k = SigningKey::from_bytes(&[106; 32]);
    let c = a.bootstrap_challenge(k.verifying_key().to_bytes()).unwrap();
    a.bootstrap_finish(&c.id, &k.sign(&c.transcript).to_bytes())
        .unwrap();
    let c = a.login_challenge(k.verifying_key().to_bytes()).unwrap();
    let token = a
        .login_finish(&c.id, &k.sign(&c.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned();
    let auth = Arc::new(Mutex::new(a));
    let c: rustsimhub_auth::Challenge = serde_json::from_value(
        round_trip(
            AuthCommand::SessionChallenge {
                token: token.clone(),
            },
            auth.clone(),
        )
        .await,
    )
    .unwrap();
    let request = || AuthCommand::RenewSession {
        token: token.clone(),
        challenge_id: c.id.clone(),
        signature: k.sign(&c.transcript).to_bytes().to_vec(),
    };
    let reply = round_trip(request(), auth.clone()).await;
    assert_eq!(reply["renewed"], true);
    assert_eq!(reply["expires_in_seconds"], 86_400);
    assert_eq!(reply["recent_owner_login_refreshed"], false);
    let continued = reply["token"].as_str().unwrap().to_owned();
    assert_ne!(continued, token);
    assert_eq!(continued.len(), 64);
    assert!(
        round_trip(AuthCommand::Health { token: continued }, auth.clone())
            .await
            .get("error")
            .is_none()
    );
    assert!(round_trip(
        AuthCommand::Health {
            token: token.clone()
        },
        auth.clone()
    )
    .await
    .get("error")
    .is_none());
    assert!(round_trip(request(), auth).await.get("error").is_some());
}

#[tokio::test]
async fn sms_trash_round_trip_preserves_identity_and_rejects_unsigned_mutation() {
    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let h = store.handle();
    let mut a = Auth::new(Identity::open(i.path()).unwrap(), h.clone()).unwrap();
    let key = SigningKey::from_bytes(&[96; 32]);
    let c = a
        .bootstrap_challenge(key.verifying_key().to_bytes())
        .unwrap();
    a.bootstrap_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap();
    let c = a.login_challenge(key.verifying_key().to_bytes()).unwrap();
    let token = a
        .login_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned();
    let auth = Arc::new(Mutex::new(a));
    let line = h
        .observe_line(rustsimhub_storage::LineObservation {
            backend: "synthetic".into(),
            fingerprint: Some([2; 32]),
            status: rustsimhub_storage::LineStatus::Ready,
        })
        .unwrap()
        .line;
    let id = h
        .receive_sms(rustsimhub_storage::IncomingSms {
            line,
            source: "synthetic".into(),
            sender: "synthetic".into(),
            timestamp: "synthetic".into(),
            text: "synthetic body".into(),
            data: vec![],
        })
        .unwrap()
        .id;
    assert_eq!(
        round_trip(
            AuthCommand::SmsManagementStatus {
                token: token.clone()
            },
            auth.clone()
        )
        .await["available"],
        true
    );
    assert_eq!(
        round_trip(
            AuthCommand::DeleteSms {
                token: "0".repeat(64),
                sms_id: id.clone()
            },
            auth.clone()
        )
        .await["error"],
        "denied"
    );
    let search = |token, line| AuthCommand::SmsSearch {
        token,
        query: rustsimhub_domain::sms_search::SmsQuery {
            field: rustsimhub_domain::sms_search::SmsField::Any,
            term: "BoDy".into(),
            current_line: Some(line),
            before: None,
            visibility_seq: None,
        },
    };
    let page = round_trip(search(token.clone(), line), auth.clone()).await;
    assert_eq!(page["messages"][0]["id"], id);
    assert_eq!(page["messages"][0]["display"]["preview"], "synthetic body");
    assert_eq!(page["has_more"], false);
    assert!(!page.to_string().contains("BoDy"));
    assert_eq!(
        round_trip(search("0".repeat(64), line), auth.clone()).await["error"],
        "denied"
    );
    let stale = rustsimhub_domain::LineEpoch(line.0 + 1);
    assert_eq!(
        round_trip(search(token.clone(), stale), auth.clone()).await["error"],
        "records_changed"
    );
    let result = round_trip(
        AuthCommand::DeleteSms {
            token: token.clone(),
            sms_id: id.clone(),
        },
        auth.clone(),
    )
    .await;
    assert_eq!(result["sms_id"], id);
    assert_eq!(result["deleted"], true);
    let recent = round_trip(
        AuthCommand::InboxRecent {
            token: token.clone(),
            before: None,
            limit: 16,
        },
        auth.clone(),
    )
    .await;
    assert_eq!(recent["messages"], serde_json::json!([]));
    assert_eq!(recent["total"], 0, "deleted rows leave the count");
    assert_eq!(
        round_trip(search(token.clone(), line), auth.clone()).await["messages"],
        serde_json::json!([])
    );
    assert_eq!(
        round_trip(
            AuthCommand::Inbox {
                token: token.clone(),
                after: None,
                limit: 16
            },
            auth.clone()
        )
        .await["messages"],
        serde_json::json!([])
    );
    assert_eq!(
        round_trip(
            AuthCommand::DeletedInbox {
                token: token.clone(),
                after: None,
                limit: 16
            },
            auth.clone()
        )
        .await["messages"][0]["id"],
        id
    );
    assert_eq!(
        round_trip(
            AuthCommand::DeletedSmsDetail {
                token: token.clone(),
                sms_id: id.clone()
            },
            auth.clone()
        )
        .await["text"],
        "synthetic body"
    );
    assert_eq!(
        round_trip(
            AuthCommand::RestoreSms {
                token: token.clone(),
                sms_id: id.clone()
            },
            auth.clone()
        )
        .await["deleted"],
        false
    );
    assert_eq!(
        round_trip(
            AuthCommand::SmsDetail {
                token,
                sms_id: id.clone()
            },
            auth
        )
        .await["summary"]["id"],
        id
    );
}

#[tokio::test]
async fn graceful_shutdown_closes_store_and_restarts_on_same_socket() {
    let d = directory();
    let i = directory();
    let r = directory();
    let socket = r.path().join("core.sock");
    for _ in 0..2 {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let server = serve_until(
            socket.to_str().unwrap(),
            rustix::process::geteuid().as_raw(),
            d.path().to_str().unwrap(),
            i.path().to_str().unwrap(),
            async {
                let _ = rx.await;
            },
        );
        let client = async {
            timeout(Duration::from_secs(5), async {
                while !socket.exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            let mut s = UnixStream::connect(&socket).await.unwrap();
            let req = rustsimhub_wire::AuthRequest {
                protocol: 2,
                id: "shutdown".into(),
                command: AuthCommand::Identity {},
            };
            write_frame(&mut s, &serde_json::to_vec(&req).unwrap())
                .await
                .unwrap();
            let response: Response =
                serde_json::from_slice(&read_frame(&mut s).await.unwrap()).unwrap();
            assert!(response.result["public_key"].is_array());
            tx.send(()).unwrap();
        };
        let (result, _) = tokio::join!(server, client);
        result.unwrap();
        assert!(!socket.exists());
        let store = Store::open(d.path()).unwrap();
        assert!(store.handle().identity_public_key().unwrap().is_some());
        drop(store);
    }
}
#[tokio::test]
async fn public_identity_survives_auth_contention_without_granting_access() {
    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let auth = Auth::open(i.path(), store.handle()).unwrap();
    let expected = auth.public_key();
    let providers = Providers {
        device_public_key: Some(expected),
        ..Providers::default()
    };
    let auth = Arc::new(Mutex::new(auth));
    // Hold the same lock as a concurrent session operation, on a separate thread.
    let (entered, ready) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let other = auth.clone();
    let worker = std::thread::spawn(move || {
        let _guard = other.lock().unwrap();
        entered.send(()).unwrap();
        let _ = wait.recv_timeout(Duration::from_secs(5));
    });
    ready.await.unwrap();
    let reply = timeout(
        Duration::from_secs(2),
        round_trip_with_providers(AuthCommand::Identity {}, auth.clone(), providers.clone()),
    )
    .await
    .unwrap();
    let protected = round_trip_with_providers(
        AuthCommand::Health {
            token: "0".repeat(64),
        },
        auth.clone(),
        providers.clone(),
    )
    .await;
    release.send(()).unwrap();
    worker.join().unwrap();
    assert_eq!(
        reply,
        json!({"public_key":expected,"signature_algorithm":"ed25519","protocol":AUTH_PROTOCOL,"owner_setup_available":false})
    );
    assert_eq!(protected["error"], "busy");
    assert_eq!(
        round_trip_with_providers(
            AuthCommand::Health {
                token: "0".repeat(64)
            },
            auth,
            providers
        )
        .await["error"],
        "denied"
    );
}
#[tokio::test]
async fn public_identity_keeps_live_setup_state_and_fails_closed_on_poison() {
    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let auth = Auth::open(i.path(), store.handle()).unwrap();
    let path = i.path().join("setup.code");
    rustsimhub_auth::write_private_new(&path, &[11; 32]).unwrap();
    let mut providers = Providers {
        device_public_key: Some(auth.public_key()),
        setup: Some(Arc::new(Mutex::new(
            rustsimhub_auth::LocalSetup::load(&path).unwrap(),
        ))),
        ..Providers::default()
    };
    let auth = Arc::new(Mutex::new(auth));
    let query = || AuthCommand::Identity {};
    assert_eq!(
        round_trip_with_providers(query(), auth.clone(), providers.clone()).await
            ["owner_setup_available"],
        true
    );
    providers.setup = None;
    assert_eq!(
        round_trip_with_providers(query(), auth.clone(), providers.clone()).await
            ["owner_setup_available"],
        false
    );
    let other = auth.clone();
    assert!(std::thread::spawn(move || {
        let _guard = other.lock().unwrap();
        panic!("test poisoned auth");
    })
    .join()
    .is_err());
    let reply = round_trip_with_providers(query(), auth, providers).await;
    assert_eq!(reply, json!({"ok":false,"error":"denied"}));
}

fn directory() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    d
}
async fn round_trip(command: AuthCommand, auth: Arc<Mutex<Auth>>) -> Value {
    round_trip_setup(command, auth, None).await
}
async fn round_trip_setup(
    command: AuthCommand,
    auth: Arc<Mutex<Auth>>,
    setup: Option<Arc<Mutex<rustsimhub_auth::LocalSetup>>>,
) -> Value {
    round_trip_with_providers(
        command,
        auth,
        Providers {
            setup,
            ..Providers::default()
        },
    )
    .await
}
async fn round_trip_with_providers(
    command: AuthCommand,
    auth: Arc<Mutex<Auth>>,
    providers: Providers,
) -> Value {
    let (mut sender, mut receiver) = UnixStream::pair().unwrap();
    let task = tokio::spawn(async move {
        handle(&mut receiver, auth, None, None, None, providers)
            .await
            .unwrap();
    });
    let req = rustsimhub_wire::AuthRequest {
        protocol: 2,
        id: "test".into(),
        command,
    };
    write_frame(&mut sender, &serde_json::to_vec(&req).unwrap())
        .await
        .unwrap();
    let response: Response =
        serde_json::from_slice(&read_frame(&mut sender).await.unwrap()).unwrap();
    task.await.unwrap();
    response.result
}
#[tokio::test]
async fn open_setup_claim_is_refused_without_a_ready_first_setup_hotspot() {
    let d = directory();
    let i = directory();
    let config = directory();
    let store = Store::open(d.path()).unwrap();
    let auth = Arc::new(Mutex::new(Auth::open(i.path(), store.handle()).unwrap()));
    let path = config.path().join("setup.code");
    rustsimhub_auth::write_private_new(&path, &[11; 32]).unwrap();
    let setup = Some(Arc::new(Mutex::new(
        rustsimhub_auth::LocalSetup::load(&path).unwrap(),
    )));
    let key = SigningKey::from_bytes(&[73; 32]);
    // An open window exists, but no first-setup AP is Ready: the code-less claim is denied
    // and nothing is created, so the coded path still works afterwards.
    let open = round_trip_setup(
        AuthCommand::SetupOpenChallenge {
            public_key: key.verifying_key().to_bytes(),
        },
        auth.clone(),
        setup.clone(),
    )
    .await;
    assert!(open.get("error").is_some());
    let finish = round_trip_setup(
        AuthCommand::SetupOpenFinish {
            challenge_id: "ab".repeat(32),
            signature: vec![0; 64],
        },
        auth.clone(),
        setup.clone(),
    )
    .await;
    assert!(finish.get("error").is_some());
    assert!(store.handle().principals().unwrap().is_empty());
    assert!(setup
        .as_ref()
        .is_some_and(|s| s.lock().unwrap().available()));
}
#[tokio::test]
async fn setup_ipc_is_opt_in_private_code_bound_signed_and_cannot_replace_owner() {
    let d = directory();
    let i = directory();
    let config = directory();
    let store = Store::open(d.path()).unwrap();
    let auth = Arc::new(Mutex::new(Auth::open(i.path(), store.handle()).unwrap()));
    let key = SigningKey::from_bytes(&[72; 32]);
    let public = key.verifying_key().to_bytes();
    let code = "0b".repeat(32);
    let request = || AuthCommand::SetupChallenge {
        setup_code: code.clone(),
        public_key: public,
    };
    assert!(round_trip(request(), auth.clone())
        .await
        .get("error")
        .is_some());
    assert_eq!(
        round_trip(AuthCommand::Identity {}, auth.clone()).await["owner_setup_available"],
        false
    );
    let path = config.path().join("setup.code");
    rustsimhub_auth::write_private_new(&path, &[11; 32]).unwrap();
    let setup = Some(Arc::new(Mutex::new(
        rustsimhub_auth::LocalSetup::load(&path).unwrap(),
    )));
    let bad = round_trip_setup(
        AuthCommand::SetupChallenge {
            setup_code: "00".repeat(32),
            public_key: public,
        },
        auth.clone(),
        setup.clone(),
    )
    .await;
    assert!(bad.get("error").is_some());
    let c: rustsimhub_auth::Challenge =
        serde_json::from_value(round_trip_setup(request(), auth.clone(), setup.clone()).await)
            .unwrap();
    let signature = key.sign(&c.transcript).to_bytes().to_vec();
    let finish = || AuthCommand::SetupFinish {
        setup_code: code.clone(),
        challenge_id: c.id.clone(),
        signature: signature.clone(),
    };
    assert_eq!(
        round_trip_setup(finish(), auth.clone(), setup.clone()).await["owner_initialized"],
        true
    );
    assert!(round_trip_setup(finish(), auth.clone(), setup.clone())
        .await
        .get("error")
        .is_some());
    assert!(round_trip_setup(request(), auth.clone(), setup.clone())
        .await
        .get("error")
        .is_some());
    assert_eq!(
        round_trip_setup(AuthCommand::Identity {}, auth.clone(), setup).await
            ["owner_setup_available"],
        false
    );
    let c: rustsimhub_auth::Challenge = serde_json::from_value(
        round_trip(AuthCommand::Challenge { public_key: public }, auth.clone()).await,
    )
    .unwrap();
    let result = round_trip(
        AuthCommand::Authenticate {
            challenge_id: c.id,
            signature: key.sign(&c.transcript).to_bytes().to_vec(),
        },
        auth,
    )
    .await;
    assert!(result["token"].as_str().is_some_and(|v| v.len() == 64));
}
#[tokio::test]
async fn ipc_requires_proof_and_checks_revocation_even_from_same_uid() {
    let d = directory();
    let i = directory();
    let s = Store::open(d.path()).unwrap();
    let mut a = Auth::new(Identity::open(i.path()).unwrap(), s.handle()).unwrap();
    let k = SigningKey::from_bytes(&[41; 32]);
    let key = k.verifying_key().to_bytes();
    let c = a.bootstrap_challenge(key).unwrap();
    a.bootstrap_finish(&c.id, &k.sign(&c.transcript).to_bytes())
        .unwrap();
    let auth = Arc::new(Mutex::new(a));
    assert_eq!(
        round_trip(
            AuthCommand::Health {
                token: "0".repeat(64)
            },
            auth.clone()
        )
        .await["error"],
        "denied"
    );
    assert_eq!(
        round_trip(
            AuthCommand::SystemStatus {
                token: "0".repeat(64)
            },
            auth.clone()
        )
        .await["error"],
        "denied"
    );
    for command in [
        AuthCommand::GnssStatus {
            token: "0".repeat(64),
        },
        AuthCommand::ProcessList {
            token: "0".repeat(64),
        },
        AuthCommand::DeviceHealth {
            token: "0".repeat(64),
            window_minutes: Some(60),
        },
        AuthCommand::InboxRecent {
            token: "0".repeat(64),
            before: None,
            limit: 16,
        },
        AuthCommand::CallsRecent {
            token: "0".repeat(64),
            before: None,
            limit: 16,
        },
    ] {
        assert_eq!(round_trip(command, auth.clone()).await["error"], "denied");
    }
    let c = round_trip(AuthCommand::Challenge { public_key: key }, auth.clone()).await;
    let transcript: Vec<u8> = serde_json::from_value(c["transcript"].clone()).unwrap();
    let id = c["id"].as_str().unwrap().to_owned();
    let proof = k.sign(&transcript).to_bytes().to_vec();
    let result = round_trip(
        AuthCommand::Authenticate {
            challenge_id: id.clone(),
            signature: proof.clone(),
        },
        auth.clone(),
    )
    .await;
    let token = result["token"].as_str().unwrap().to_owned();
    let health = round_trip(
        AuthCommand::Health {
            token: token.clone(),
        },
        auth.clone(),
    )
    .await;
    assert_eq!(health["ok"], true);
    assert_eq!(health["nkn_status_api"], false);
    assert_eq!(health["nkn_control_api"], false);
    assert_eq!(
        round_trip(
            AuthCommand::GnssStatus {
                token: token.clone(),
            },
            auth.clone(),
        )
        .await,
        json!({"schema":1,"available":false})
    );
    let snapshot = round_trip(
        AuthCommand::ProcessList {
            token: token.clone(),
        },
        auth.clone(),
    )
    .await;
    let rows = snapshot["processes"].as_array().unwrap();
    assert!(!rows.is_empty());
    if snapshot["truncated"] == false {
        assert!(rows.iter().any(|row| row["pid"] == std::process::id()));
    }
    assert!(rows.iter().all(|row| row.as_object().unwrap().len() == 4));
    // Full pairing and revoke flow over framed IPC; UID alone is never business authority.
    use rustsimhub_policy::Kind;
    round_trip(
        AuthCommand::OpenPairing {
            token: token.clone(),
        },
        auth.clone(),
    )
    .await;
    let client = SigningKey::from_bytes(&[42; 32]);
    let client_key = client.verifying_key().to_bytes();
    let scopes = vec![Scope::StatusRead];
    let c = round_trip(
        AuthCommand::PairChallenge {
            public_key: client_key,
            kind: Kind::Nas,
            scopes: scopes.clone(),
        },
        auth.clone(),
    )
    .await;
    let transcript: Vec<u8> = serde_json::from_value(c["transcript"].clone()).unwrap();
    let client_proof = client.sign(&transcript).to_bytes().to_vec();
    let pending = round_trip(
        AuthCommand::PairProof {
            challenge_id: c["id"].as_str().unwrap().into(),
            signature: client_proof,
        },
        auth.clone(),
    )
    .await;
    let approved = round_trip(
        AuthCommand::Approve {
            token: token.clone(),
            pairing_id: pending["pairing_id"].as_str().unwrap().into(),
            public_key: client_key,
            kind: Kind::Nas,
            scopes,
        },
        auth.clone(),
    )
    .await;
    assert_eq!(approved["kind"], "nas");
    let c = round_trip(
        AuthCommand::Challenge {
            public_key: client_key,
        },
        auth.clone(),
    )
    .await;
    let transcript: Vec<u8> = serde_json::from_value(c["transcript"].clone()).unwrap();
    let client_session = round_trip(
        AuthCommand::Authenticate {
            challenge_id: c["id"].as_str().unwrap().into(),
            signature: client.sign(&transcript).to_bytes().to_vec(),
        },
        auth.clone(),
    )
    .await;
    let client_token = client_session["token"].as_str().unwrap().to_owned();
    for command in [
        AuthCommand::GnssStatus {
            token: client_token.clone(),
        },
        AuthCommand::ProcessList {
            token: client_token.clone(),
        },
        AuthCommand::NetworkDiagnostics {
            token: client_token.clone(),
        },
        AuthCommand::SetNetworkPolicy {
            token: client_token.clone(),
            request_id: "11111111-1111-4111-8111-111111111111".into(),
            enabled: false,
            limit_bytes: 1000000,
            reset_day: 1,
            acknowledge_meter_gap: false,
        },
        AuthCommand::ConfigurationIndicator {
            token: client_token.clone(),
            view_id: "11111111-1111-4111-8111-111111111111".into(),
            active: true,
        },
        AuthCommand::NotificationRead {
            token: client_token.clone(),
            entity: "sms".into(),
            record_id: "11111111-1111-4111-8111-111111111111".into(),
        },
        AuthCommand::NotificationRead {
            token: client_token.clone(),
            entity: "calls".into(),
            record_id: "11111111-1111-4111-8111-111111111111".into(),
        },
    ] {
        assert_eq!(round_trip(command, auth.clone()).await["error"], "denied");
    }
    assert_eq!(
        round_trip(
            AuthCommand::Health {
                token: client_token.clone()
            },
            auth.clone()
        )
        .await["ok"],
        true
    );
    assert_eq!(
        round_trip(
            AuthCommand::OpenPairing {
                token: client_token.clone()
            },
            auth.clone()
        )
        .await["error"],
        "denied"
    );
    assert_eq!(
        round_trip(
            AuthCommand::Revoke {
                token: token.clone(),
                public_key: client_key
            },
            auth.clone()
        )
        .await["ok"],
        true
    );
    assert_eq!(
        round_trip(
            AuthCommand::Health {
                token: client_token
            },
            auth.clone()
        )
        .await["error"],
        "denied"
    );
    assert_eq!(
        round_trip(
            AuthCommand::Authenticate {
                challenge_id: id,
                signature: proof
            },
            auth.clone()
        )
        .await["error"],
        "denied"
    );
    // A new daemon instance cannot use the same token, even with identical UID and DB.
    let new = Arc::new(Mutex::new(
        Auth::new(Identity::open(i.path()).unwrap(), s.handle()).unwrap(),
    ));
    assert_eq!(
        round_trip(AuthCommand::Health { token }, new).await["error"],
        "denied"
    );
}
#[tokio::test]
async fn authenticated_endpoint_rejects_legacy_protocol_without_upgrade() {
    let d = directory();
    let i = directory();
    let s = Store::open(d.path()).unwrap();
    let a = Arc::new(Mutex::new(
        Auth::new(Identity::open(i.path()).unwrap(), s.handle()).unwrap(),
    ));
    let (mut tx, mut rx) = UnixStream::pair().unwrap();
    write_frame(&mut tx, br#"{"protocol":1,"id":"a","command":"health"}"#)
        .await
        .unwrap();
    assert!(handle(&mut rx, a, None, None, None, Providers::default())
        .await
        .is_err());
}

#[tokio::test]
async fn owner_update_receipt_survives_reopening_the_inbox_and_rejects_conflicts() {
    use rustsimhub_wire::{UpdateUpload, UPDATE_INBOX_ACCEPTED, UPDATE_INBOX_NAME};
    use sha2::{Digest, Sha256};
    use tokio::io::AsyncWriteExt;

    async fn send(
        auth: Arc<Mutex<Auth>>,
        inbox: Arc<crate::update_upload::Inbox>,
        command: AuthCommand,
        payload: &[u8],
    ) -> Value {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        let task = tokio::spawn(async move {
            handle(
                &mut server,
                auth,
                None,
                None,
                None,
                Providers {
                    update_upload: Some(inbox),
                    ..Providers::default()
                },
            )
            .await
            .unwrap();
        });
        let request = rustsimhub_wire::AuthRequest {
            protocol: AUTH_PROTOCOL,
            id: "update-test".into(),
            command,
        };
        write_frame(&mut client, &serde_json::to_vec(&request).unwrap())
            .await
            .unwrap();
        client.write_all(payload).await.unwrap();
        client.shutdown().await.unwrap();
        let bytes = read_frame(&mut client).await.unwrap();
        let answer: Response = serde_json::from_slice(&bytes).unwrap();
        task.await.unwrap();
        answer.result
    }

    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let mut auth = Auth::new(Identity::open(i.path()).unwrap(), store.handle()).unwrap();
    let signing = SigningKey::from_bytes(&[113; 32]);
    let key = signing.verifying_key().to_bytes();
    let claim = auth.bootstrap_challenge(key).unwrap();
    auth.bootstrap_finish(&claim.id, &signing.sign(&claim.transcript).to_bytes())
        .unwrap();
    let login = auth.login_challenge(key).unwrap();
    let token = auth
        .login_finish(&login.id, &signing.sign(&login.transcript).to_bytes())
        .unwrap();
    let token = token.expose().to_owned();
    let auth = Arc::new(Mutex::new(auth));
    let inbox = Arc::new(crate::update_upload::Inbox::new(d.path()));
    let body = b"opaque package bytes already checked by Edge";
    let upload = UpdateUpload {
        request_id: "12345678-1234-4234-8234-123456789abc".into(),
        manifest_sha256: "c".repeat(64),
        bundle_sha256: format!("{:x}", Sha256::digest(body)),
        epoch: 114,
        length: body.len() as u32,
    };
    let submit =
        |token: String, upload: UpdateUpload| AuthCommand::SubmitUpdateUpload { token, upload };
    let rejected = send(
        auth.clone(),
        inbox.clone(),
        submit("f".repeat(64), upload.clone()),
        &[],
    )
    .await;
    assert_eq!(rejected["error"], "denied");
    let denied = send(
        auth.clone(),
        inbox.clone(),
        AuthCommand::UpdateUploadStatus {
            token: "f".repeat(64),
        },
        &[],
    )
    .await;
    assert_eq!(denied["error"], "denied");
    assert!(denied.get("trial_space").is_none());
    let damaged = vec![0; body.len()];
    assert_eq!(
        send(
            auth.clone(),
            inbox.clone(),
            submit(token.clone(), upload.clone()),
            &damaged
        )
        .await["error"],
        "invalid_update"
    );
    let file = d.path().join(UPDATE_INBOX_NAME).join(UPDATE_INBOX_ACCEPTED);
    assert!(!file.exists());

    let receipt = send(
        auth.clone(),
        inbox.clone(),
        submit(token.clone(), upload.clone()),
        body,
    )
    .await;
    assert_eq!(receipt["state"], "received");
    assert_eq!(receipt["request_id"], upload.request_id);
    let persisted = std::fs::read(&file).unwrap();
    assert!(!persisted
        .windows(token.len())
        .any(|x| x == token.as_bytes()));
    let reopened = Arc::new(crate::update_upload::Inbox::new(d.path()));
    let status = send(
        auth.clone(),
        reopened.clone(),
        AuthCommand::UpdateUploadStatus {
            token: token.clone(),
        },
        &[],
    )
    .await;
    assert_eq!(status["receipt"], receipt);
    assert_eq!(status["upload_space"]["reserve_bytes"], 16 * 1024 * 1024);
    assert!(status
        .get("trial_space")
        .is_some_and(|value| value.is_null()));
    assert!(status["upload_space"]["available_bytes"].as_u64().unwrap() > 0);
    assert_eq!(
        send(
            auth.clone(),
            reopened.clone(),
            submit(token.clone(), upload.clone()),
            body
        )
        .await,
        receipt
    );
    let other = UpdateUpload {
        request_id: "12345678-1234-4234-8234-123456789abd".into(),
        ..upload.clone()
    };
    assert_eq!(
        send(
            auth.clone(),
            reopened.clone(),
            submit(token.clone(), other.clone()),
            body
        )
        .await["error"],
        "update_pending"
    );
    assert_eq!(std::fs::read(&file).unwrap(), persisted);
    let wrong = AuthCommand::DiscardUpdateUpload {
        token: token.clone(),
        request_id: other.request_id,
    };
    assert_eq!(
        send(auth.clone(), reopened.clone(), wrong, &[]).await["error"],
        "update_pending"
    );
    let discard = AuthCommand::DiscardUpdateUpload {
        token,
        request_id: upload.request_id,
    };
    assert_eq!(send(auth, reopened, discard, &[]).await["discarded"], true);
    assert!(!file.exists());
}

#[tokio::test]
async fn update_preferences_are_readable_by_edge_and_changed_only_by_the_owner() {
    use rustsimhub_wire::UpdateSettings;
    let d = directory();
    let i = directory();
    let store = Store::open(d.path()).unwrap();
    let mut auth = Auth::new(Identity::open(i.path()).unwrap(), store.handle()).unwrap();
    let signing = SigningKey::from_bytes(&[113; 32]);
    let key = signing.verifying_key().to_bytes();
    let claim = auth.bootstrap_challenge(key).unwrap();
    auth.bootstrap_finish(&claim.id, &signing.sign(&claim.transcript).to_bytes())
        .unwrap();
    let login = auth.login_challenge(key).unwrap();
    let token = auth
        .login_finish(&login.id, &signing.sign(&login.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned();
    let auth = Arc::new(Mutex::new(auth));
    let path = d.path().join(crate::update_preferences::FILE);
    let call = |token: Option<&str>, set| {
        round_trip_with_providers(
            AuthCommand::UpdatePreferences {
                token: token.map(Into::into),
                set,
            },
            auth.clone(),
            Providers {
                update_preferences: Some(path.clone()),
                ..Providers::default()
            },
        )
    };
    let defaults = json!({"update_preferences":{"auto":true,"beta":false,"p2p":false}});
    let quiet = UpdateSettings {
        auto: false,
        beta: true,
        p2p: false,
    };
    assert_eq!(call(None, None).await, defaults);
    let stranger = "0".repeat(64);
    assert_eq!(call(Some(&stranger), None).await["error"], "denied");
    assert_eq!(call(Some(&stranger), Some(quiet)).await["error"], "denied");
    assert!(!path.exists());
    let saved = json!({"update_preferences":{"auto":false,"beta":true,"p2p":false}});
    assert_eq!(call(Some(&token), Some(quiet)).await, saved);
    assert_eq!(call(None, None).await, saved);
    let sharing = UpdateSettings { p2p: true, ..quiet };
    assert_eq!(
        call(Some(&token), Some(sharing)).await["update_preferences"]["p2p"],
        true
    );
    assert_eq!(call(None, None).await["update_preferences"]["p2p"], true);
    // A damaged file never silently turns sharing back on; the owner can repair it.
    std::fs::write(&path, b"{").unwrap();
    assert_eq!(call(None, None).await["error"], "preferences_unavailable");
    assert_eq!(call(Some(&token), Some(quiet)).await, saved);
    // The tokenless form cannot carry a change at all.
    let request = |set| rustsimhub_wire::AuthRequest {
        protocol: AUTH_PROTOCOL,
        id: "preferences".into(),
        command: AuthCommand::UpdatePreferences { token: None, set },
    };
    let bytes = serde_json::to_vec(&request(Some(quiet))).unwrap();
    assert!(rustsimhub_wire::parse_auth_request(&bytes).is_err());
    let bytes = serde_json::to_vec(&request(None)).unwrap();
    assert!(rustsimhub_wire::parse_auth_request(&bytes).is_ok());
}
