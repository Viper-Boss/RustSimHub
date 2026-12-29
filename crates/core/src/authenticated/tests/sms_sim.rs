// SPDX-License-Identifier: AGPL-3.0-only
//! Offline SMS-01 / SMS-08 tests. No modem or sender is registered.
use super::*;
use rustsimhub_domain::{HistoryEntity, LineEpoch, SmsState};
use rustsimhub_storage::{Handle, IncomingSms, LineObservation, LineStatus};
use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
};

fn line(h: &Handle, sim: u8) -> LineEpoch {
    h.observe_line(LineObservation {
        backend: "synthetic-sync".into(),
        fingerprint: Some([sim; 32]),
        status: LineStatus::Ready,
    })
    .unwrap()
    .line
}

fn message(line: LineEpoch, n: usize) -> IncomingSms {
    IncomingSms {
        line,
        source: format!("synthetic/{n}"),
        sender: "synthetic".into(),
        timestamp: "synthetic-time".into(),
        text: format!("synthetic-{n}"),
        data: vec![],
    }
}

fn claim(a: &mut Auth, key: &SigningKey) -> rustsimhub_policy::Principal {
    let c = a
        .bootstrap_challenge(key.verifying_key().to_bytes())
        .unwrap();
    a.bootstrap_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap()
}

// Feed tokens through stdin, never command-line arguments or logs.
async fn post(command: Value) -> Value {
    tokio::task::spawn_blocking(move || {
        let mut curl = Command::new("curl")
            .args([
                "-q",
                "-fsS",
                "--max-time",
                "5",
                "--cacert",
                "tls/cert.pem",
                "-H",
                "Origin: https://127.0.0.1:8443",
                "-H",
                "x-rustsimhub-request: 2",
                "-H",
                "Content-Type: application/json",
                "--data-binary",
                "@-",
                "https://127.0.0.1:8443/api/v2",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        serde_json::to_writer(
            curl.stdin.take().unwrap(),
            &json!({"protocol":2,"id":"sms","command":command}),
        )
        .unwrap();
        let output = curl.wait_with_output().unwrap();
        assert!(output.status.success());
        let response: Response = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(response.id, "sms");
        response.result
    })
    .await
    .unwrap()
}

async fn session(key: &SigningKey) -> String {
    let c = post(json!({"op":"challenge","public_key":key.verifying_key().to_bytes()})).await;
    let bytes: Vec<u8> = serde_json::from_value(c["transcript"].clone()).unwrap();
    let response=post(json!({"op":"authenticate","challenge_id":c["id"],"signature":key.sign(&bytes).to_bytes().to_vec()})).await;
    response["token"].as_str().unwrap().into()
}

async fn recent(token: &str, limit: usize) -> Vec<Value> {
    let mut rows = vec![];
    let mut before = Value::Null;
    for _ in 0..12 {
        let page =
            post(json!({"op":"inbox_recent","token":token,"before":before,"limit":limit})).await;
        let messages = page["messages"].as_array().unwrap();
        if messages.is_empty() {
            assert_eq!(page["total"], rows.len());
            return rows;
        }
        rows.extend(messages.iter().cloned());
        before = page["cursor"].clone();
    }
    panic!("SMS pagination never ended");
}

async fn exercise(h: &Handle, owner: &str, reader: &str) {
    let original = line(h, 1);
    let ids: Vec<_> = (0..9)
        .map(|n| h.receive_sms(message(original, n)).unwrap().id)
        .collect();
    let start = recent(reader, 2).await;
    assert_eq!(start, recent(owner, 4).await);
    assert_eq!(start.len(), 9);
    assert!(start.iter().all(|m| m["read"] == false));
    let detail = json!({"op":"sms_detail","token":reader,"sms_id":ids[0]});
    assert_eq!(post(detail.clone()).await["text"], "synthetic-0");
    let mut after = post(json!({"op":"inbox_events","token":reader,"after":null,"limit":32})).await
        ["cursor"]
        .clone();
    assert!(after["seq"].is_string());
    // Reader disconnects here. The owner reads one row, removes two and restores one.
    let read = json!({"op":"notification_read","token":owner,"entity":"sms","record_id":ids[1]});
    assert_eq!(post(read.clone()).await["ok"], true);
    assert_eq!(post(read).await["ok"], true);
    for id in &ids[..2] {
        assert_eq!(
            post(json!({"op":"delete_sms","token":owner,"sms_id":id})).await["deleted"],
            true
        );
    }
    assert_eq!(
        post(json!({"op":"restore_sms","token":owner,"sms_id":ids[1]})).await["deleted"],
        false
    );
    let next = line(h, 2);
    assert_ne!(original, next);
    assert!(h.receive_sms(message(original, 2)).is_err());
    let new = h.receive_sms(message(next, 1)).unwrap().id;
    assert_ne!(new, ids[1]);
    crate::status_led::initialize(h.clone()).await;
    // Replay one event per request, retry a page before advancing the checkpoint.
    for (kind, id, epoch) in [
        ("sms_deleted", Some(&ids[0]), original),
        ("sms_deleted", Some(&ids[1]), original),
        ("sms_restored", Some(&ids[1]), original),
        ("line_changed", None, next),
        ("sms_received", Some(&new), next),
    ] {
        let request = json!({"op":"inbox_events","token":reader,"after":after,"limit":1});
        let page = post(request.clone()).await;
        assert_eq!(page, post(request).await);
        assert_eq!(page["events"].as_array().unwrap().len(), 1);
        let event = &page["events"][0];
        assert_eq!(event["kind"], kind);
        assert_eq!(event["sms_id"], json!(id));
        assert_eq!(event["line"], epoch.0);
        assert_ne!(page["cursor"], after);
        after = page["cursor"].clone();
    }
    assert_eq!(
        post(json!({"op":"inbox_events","token":reader,"after":after,"limit":1})).await["events"],
        json!([])
    );
    assert_eq!(post(detail).await["error"], "denied");
    assert_eq!(
        post(json!({"op":"notification_read","token":reader,"entity":"sms","record_id":ids[0]}))
            .await["error"],
        "denied"
    );
    let rows = recent(reader, 3).await;
    assert_eq!(rows, recent(owner, 5).await);
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[0]["id"], new);
    assert_eq!(rows[0]["line"], next.0);
    assert_eq!(rows[0]["read"], false);
    for (row, id) in rows[1..].iter().zip(ids[1..].iter().rev()) {
        assert_eq!(row["id"], *id);
        assert_eq!(row["line"], original.0);
        assert_eq!(row["read"], id == &ids[1]);
    }
    // Synthetic checkpoint stays in the private, disposable tmpfs.
    rustsimhub_auth::write_private_new(
        Path::new("/tmp/sms/checkpoint"),
        &serde_json::to_vec(&json!({"rows":rows,"after":after,"old":reader})).unwrap(),
    )
    .unwrap();
}

// A separate namespace is required for the production LED ledger's absolute paths.
#[tokio::test]
#[ignore = "run bash tools/test-sms-edge-sync.sh in an isolated loopback namespace"]
async fn edge_sync() {
    assert_eq!(std::env::current_exe().unwrap(), Path::new("/sms-core"));
    assert_eq!(std::env::current_dir().unwrap(), Path::new("/tmp/sms"));
    let phase = std::env::var("SMS_SIM_PHASE").unwrap();
    assert!(matches!(phase.as_str(), "first" | "reopen"));
    let owner = SigningKey::from_bytes(&[61; 32]);
    let reader = SigningKey::from_bytes(&[62; 32]);
    if phase == "first" {
        for name in ["db", "identity"] {
            fs::create_dir(name).unwrap();
            fs::set_permissions(name, fs::Permissions::from_mode(0o700)).unwrap();
        }
        assert!(Command::new("/sms-edge")
            .args(["--init-tls", "tls", "127.0.0.1"])
            .stdout(Stdio::null())
            .status()
            .unwrap()
            .success());
    }
    let db = Store::open("db").unwrap();
    let h = db.handle();
    let mut a = Auth::new(Identity::open("identity").unwrap(), h.clone()).unwrap();
    if phase == "first" {
        h.approve_client(
            claim(&mut a, &owner),
            reader.verifying_key().to_bytes(),
            Kind::Client,
            rustsimhub_policy::mask(&[Scope::SmsRead]).unwrap(),
        )
        .unwrap();
    }
    crate::status_led::initialize(h.clone()).await;
    let socket = format!("/tmp/sms/{phase}.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let auth = Arc::new(Mutex::new(a));
    let server = tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            handle(
                &mut stream,
                auth.clone(),
                None,
                None,
                None,
                Providers::default(),
            )
            .await
            .unwrap();
        }
    });
    let cfg = format!("/tmp/sms/{phase}.json");
    let config = json!({"listen":"127.0.0.1:8443","origin":"https://127.0.0.1:8443","core_socket":socket,
        "core_uid":rustix::process::geteuid().as_raw(),"tls_directory":"/tmp/sms/tls"});
    rustsimhub_auth::write_private_new(Path::new(&cfg), &serde_json::to_vec(&config).unwrap())
        .unwrap();
    let mut edge = Command::new("/sms-edge")
        .args(["--serve", &cfg])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(edge.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert!(ready.starts_with("edge ready"));
    let first = session(&owner).await;
    let second = session(&reader).await;
    assert!(first != second);
    if phase == "first" {
        exercise(&h, &first, &second).await;
    } else {
        let checkpoint: Value = serde_json::from_slice(&fs::read("checkpoint").unwrap()).unwrap();
        assert_eq!(
            post(json!({"op":"inbox_recent","token":checkpoint["old"],"before":null,"limit":1}))
                .await["error"],
            "denied"
        );
        assert_eq!(json!(recent(&first, 2).await), checkpoint["rows"]);
        assert_eq!(json!(recent(&second, 4).await), checkpoint["rows"]);
        // A read-only change leaves the inbox event cursor untouched. Reloading
        // recent rows still converges for both principals, including the owner.
        let id = &checkpoint["rows"][0]["id"];
        assert_eq!(
            post(json!({"op":"notification_read","token":second,"entity":"sms","record_id":id}))
                .await["ok"],
            true
        );
        let refreshed = recent(&first, 3).await;
        assert_eq!(refreshed[0]["read"], true);
        assert_eq!(refreshed, recent(&second, 5).await);
        let tail =
            post(json!({"op":"inbox_events","token":first,"after":checkpoint["after"],"limit":1}))
                .await;
        assert_eq!(tail["events"], json!([]));
        assert_eq!(tail["cursor"], checkpoint["after"]);
    }
    edge.kill().unwrap();
    edge.wait().unwrap();
    server.abort();
    fs::write(format!("{phase}.ok"), b"ok").unwrap();
}

fn pair(a: &mut Auth, owner: &str, key: &SigningKey) -> u64 {
    let public = key.verifying_key().to_bytes();
    let scopes = [Scope::StatusRead, Scope::SmsRead];
    a.open_pairing(owner).unwrap();
    let c = a.pairing_challenge(public, Kind::Client, &scopes).unwrap();
    let proof = a
        .pairing_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap();
    a.approve(owner, &proof, public, Kind::Client, &scopes)
        .unwrap()
        .generation
}

#[tokio::test]
async fn restored_inbox_requires_fresh_grants_for_live_and_archived_sms() {
    use rustsimhub_compat::history::{import, HistoryService};
    let db = directory();
    let identity = directory();
    let archive = directory();
    let access = directory();
    let input = db.path().join("synthetic.sqlite");
    let sql = rusqlite::Connection::open(&input).unwrap();
    sql.execute_batch(include_str!(
        "../../../../compat/src/history/test-schema.sql"
    ))
    .unwrap();
    drop(sql);
    fs::set_permissions(&input, fs::Permissions::from_mode(0o600)).unwrap();
    let source = "c".repeat(64);
    import(&input, &source, archive.path()).unwrap();
    let store = Store::open(db.path()).unwrap();
    let h = store.handle();
    let mut a = Auth::new(Identity::open(identity.path()).unwrap(), h.clone()).unwrap();
    let owner = SigningKey::from_bytes(&[73; 32]);
    let reader = SigningKey::from_bytes(&[74; 32]);
    let principal = claim(&mut a, &owner);
    let token = login(&mut a, &owner);
    let generation = pair(&mut a, &token, &reader);
    let delegated = login(&mut a, &reader);
    let realm = a.durable_realm().unwrap();
    let service = |auth: &Auth, dir: &Path| {
        HistoryService::open(
            archive.path(),
            dir,
            auth.public_key(),
            &auth.durable_realm().unwrap(),
        )
    };
    let providers = |history| Providers {
        history: Some(Arc::new(Mutex::new(history))),
        ..Providers::default()
    };
    let previous = providers(service(&a, access.path()).unwrap());
    let old = Arc::new(Mutex::new(a));
    let grant = |token: &str, expected_generation| AuthCommand::GrantHistory {
        token: token.into(),
        public_key: reader.verifying_key().to_bytes(),
        expected_generation,
        source: source.clone(),
        legacy_user: Some("legacy_user_a".into()),
        entities: vec![HistoryEntity::Sms],
    };
    let page = |token: &str, after| AuthCommand::HistoryPage {
        token: token.into(),
        source: source.clone(),
        entity: HistoryEntity::Sms,
        after,
        limit: 16,
    };
    assert_eq!(
        round_trip_with_providers(grant(&token, generation), old.clone(), previous.clone()).await
            ["ok"],
        true
    );
    let before =
        round_trip_with_providers(page(&delegated, None), old.clone(), previous.clone()).await;
    assert_eq!(before["records"].as_array().unwrap().len(), 3);
    let original = line(&h, 9);
    let hidden = h.receive_sms(message(original, 1)).unwrap().id;
    h.set_sms_deleted(principal.clone(), hidden.clone(), true)
        .unwrap();
    let next = line(&h, 10);
    let visible = h.receive_sms(message(next, 1)).unwrap().id;
    assert_ne!(hidden, visible);
    let checkpoint = h.inbox_event_head().unwrap();
    let draft = h
        .prepare_sms(rustsimhub_storage::SmsRequest {
            client_id: principal.id.clone(),
            line: next,
            idempotency_key: "restore-synthetic".into(),
            recipient: "+12025550123".into(),
            text: "synthetic".into(),
        })
        .unwrap();
    assert_eq!(draft.state, SmsState::Prepared);
    let backup = directory();
    h.backup(backup.path()).unwrap();
    drop((old, previous, store));
    let target = directory();
    let restored = Store::restore(backup.path(), target.path()).unwrap();
    let rh = restored.handle();
    let mut a = Auth::new(Identity::open(identity.path()).unwrap(), rh.clone()).unwrap();
    assert_ne!(realm, a.durable_realm().unwrap());
    assert!(service(&a, access.path()).is_err());
    for key in [&owner, &reader] {
        assert!(a.login_challenge(key.verifying_key().to_bytes()).is_err());
    }
    let inactive = rh.principal(principal.public_key).unwrap().unwrap();
    assert!(!inactive.active);
    rh.recover_owner(inactive).unwrap();
    let current = login(&mut a, &owner);
    let renewed = pair(&mut a, &current, &reader);
    assert!(renewed > generation);
    let fresh = login(&mut a, &reader);
    let new_access = directory();
    let history = providers(service(&a, new_access.path()).unwrap());
    let auth = Arc::new(Mutex::new(a));
    let request = |cmd| round_trip_with_providers(cmd, auth.clone(), history.clone());
    assert_eq!(
        rh.operation(&draft.id, &principal.id).unwrap().state,
        SmsState::Unknown
    );
    assert!(rh.begin_submit(&draft.id, &principal.id).is_err());
    for stale in [token, delegated] {
        assert_eq!(
            request(AuthCommand::Inbox {
                token: stale,
                after: None,
                limit: 1
            })
            .await["error"],
            "denied"
        );
    }
    assert_eq!(
        request(AuthCommand::InboxEvents {
            token: fresh.clone(),
            after: Some(checkpoint),
            limit: 1
        })
        .await["error"],
        "denied"
    );
    assert_eq!(
        ids(auth.clone(), &fresh, 2).await.as_slice(),
        std::slice::from_ref(&visible)
    );
    let trash = |t: &str| AuthCommand::DeletedSmsDetail {
        token: t.into(),
        sms_id: hidden.clone(),
    };
    assert_eq!(request(trash(&fresh)).await["error"], "denied");
    assert_eq!(
        request(trash(&current)).await["summary"]["line"],
        original.0
    );
    assert_eq!(request(page(&fresh, None)).await["error"], "denied");
    assert_eq!(
        request(grant(&current, generation)).await["error"],
        "denied"
    );
    assert_eq!(request(grant(&current, renewed)).await["ok"], true);
    let cursor = serde_json::from_value(before["cursor"].clone()).unwrap();
    assert_eq!(request(page(&fresh, Some(cursor))).await["error"], "denied");
    let archived = request(page(&fresh, None)).await;
    let records = archived["records"].as_array().unwrap();
    assert_eq!(records.len(), 3);
    let deleted = records.iter().find(|r| r["deleted"] == true).unwrap();
    let detail = |r: &Value| AuthCommand::HistoryDetail {
        token: fresh.clone(),
        source: source.clone(),
        entity: HistoryEntity::Sms,
        record_id: r["id"].as_str().unwrap().into(),
    };
    let tombstone = request(detail(deleted)).await;
    assert_eq!(tombstone["deleted"], true);
    assert!(tombstone.get("content").is_none());
    let live = records.iter().find(|r| r["deleted"] == false).unwrap();
    assert!(request(detail(live)).await["content"].is_string());
    // An archive row number is not a live SMS UUID. The wire parser rejects it before dispatch.
    let invalid = json!({"protocol":2,"id":"sms","command":{"op":"restore_sms","token":current,"sms_id":deleted["id"]}});
    assert!(parse_auth_request(&serde_json::to_vec(&invalid).unwrap()).is_err());
    assert_eq!(
        request(AuthCommand::RevokeHistory {
            token: current.clone(),
            public_key: reader.verifying_key().to_bytes(),
            source: source.clone()
        })
        .await["ok"],
        true
    );
    assert_eq!(request(detail(live)).await["error"], "denied");
    assert_eq!(
        request(AuthCommand::RestoreSms {
            token: current,
            sms_id: hidden.clone()
        })
        .await["deleted"],
        false
    );
    assert_eq!(ids(auth, &fresh, 1).await, [hidden, visible]);
}
