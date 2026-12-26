// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::authenticated::{handle, Providers};
use crate::linux::{read_frame, write_frame};
use ed25519_dalek::{Signer, SigningKey};
use rustsimhub_auth::Identity;
use rustsimhub_domain::LineEpoch;
use rustsimhub_policy::{Kind, Scope};
use rustsimhub_storage::{IncomingSms, LineObservation, LineStatus, Store};
use rustsimhub_wire::{AuthRequest, Response, AUTH_PROTOCOL};
use std::os::unix::fs::{symlink, PermissionsExt};
use tokio::net::UnixStream;
mod history;

// HTTP outcomes are already wire outcomes in the default build. The SMTP
// candidate uses the extended wire representation instead.
pub(super) fn wire_outcome(
    result: impl Into<rustsimhub_forwarder::worker_ipc::Outcome>,
) -> rustsimhub_forwarder::worker_ipc::Outcome {
    result.into()
}

pub(super) const REQUEST: &str = "11111111-1111-4111-8111-111111111111";
pub(super) const CHANGE: &str = "22222222-2222-4222-8222-222222222222";
const TARGET: &str = "33333333-3333-4333-8333-333333333333";
const RULE: &str = "44444444-4444-4444-8444-444444444444";
fn dir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
    d
}
fn login(a: &mut Auth, key: &SigningKey) -> String {
    let c = a.login_challenge(key.verifying_key().to_bytes()).unwrap();
    a.login_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned()
}
pub(super) struct Fixture {
    pub(super) state: tempfile::TempDir,
    _identity: tempfile::TempDir,
    pub(super) store: Store,
    pub(super) auth: Arc<Mutex<Auth>>,
    pub(super) control: Controller,
    token: String,
    line: LineEpoch,
}
impl Fixture {
    pub(super) fn new() -> Self {
        let state = dir();
        let identity = dir();
        let store = Store::open(state.path()).unwrap();
        let mut a = Auth::new(Identity::open(identity.path()).unwrap(), store.handle()).unwrap();
        let key = SigningKey::from_bytes(&[126; 32]);
        let c = a
            .bootstrap_challenge(key.verifying_key().to_bytes())
            .unwrap();
        a.bootstrap_finish(&c.id, &key.sign(&c.transcript).to_bytes())
            .unwrap();
        let token = login(&mut a, &key);
        let line = store
            .handle()
            .observe_line(LineObservation {
                backend: "synthetic modem".into(),
                fingerprint: Some([19; 32]),
                status: LineStatus::Ready,
            })
            .unwrap()
            .line;
        let control = Controller::new(state.path(), store.handle());
        Self {
            state,
            _identity: identity,
            store,
            auth: Arc::new(Mutex::new(a)),
            control,
            token,
            line,
        }
    }
    pub(super) async fn request(&self, command: AuthCommand) -> Value {
        rpc(self.auth.clone(), Some(self.control.clone()), command).await
    }
    pub(super) fn configure(&self, expected: u64, request: &str, enabled: bool) -> AuthCommand {
        AuthCommand::ForwardingConfigure {
            token: self.token.clone(),
            expected_generation: expected,
            request_id: request.into(),
            policy: policy(enabled),
        }
    }
    pub(super) fn incoming(&self, name: &str) {
        self.store
            .handle()
            .receive_sms(IncomingSms {
                line: self.line,
                source: name.into(),
                sender: "synthetic sender".into(),
                timestamp: "synthetic time".into(),
                text: format!("synthetic private body {name}"),
                data: vec![],
            })
            .unwrap();
    }
}
async fn rpc(auth: Arc<Mutex<Auth>>, control: Option<Controller>, command: AuthCommand) -> Value {
    let (mut client, mut server) = UnixStream::pair().unwrap();
    let task = tokio::spawn(async move {
        handle(
            &mut server,
            auth,
            None,
            None,
            None,
            Providers {
                forwarding: control,
                ..Providers::default()
            },
        )
        .await
        .unwrap();
    });
    let bytes = serde_json::to_vec(&AuthRequest {
        protocol: AUTH_PROTOCOL,
        id: "forwarding-test".into(),
        command,
    })
    .unwrap();
    write_frame(&mut client, &bytes).await.unwrap();
    let response: Response =
        serde_json::from_slice(&read_frame(&mut client).await.unwrap()).unwrap();
    task.await.unwrap();
    assert_eq!(response.protocol, AUTH_PROTOCOL);
    assert_eq!(response.id, "forwarding-test");
    response.result
}
fn policy(enabled: bool) -> Value {
    json!({"enabled":enabled,"targets":[{"id":TARGET,"destination":{"kind":"webhook",
        "url":"https://example.invalid/path-secret?secret=synthetic-query-secret",
        "bearer":"synthetic-bearer-secret"}}],
        "rules":[{"id":RULE,"targets":[TARGET],"sender_equals":null,"body_contains":null,
            "line":null,"share":"notice"}]})
}

#[tokio::test]
async fn actual_owner_ipc_preserves_advanced_rules_and_blocks_stale_policy_edits() {
    let f = Fixture::new();
    assert_eq!(
        f.request(AuthCommand::ForwardingStatus {
            token: f.token.clone()
        })
        .await["rules_revision"],
        2
    );
    let mut advanced = policy(false);
    advanced["rules_revision"] = 2.into();
    advanced["rules"][0]["share"] = "masked_text".into();
    advanced["rules"][0]["conditions"] = json!({"body_regex":"验证码[0-9]{6}","time_window":{"start_minute":540,"end_minute":600,"utc_offset_minutes":480}});
    let command = |value: Value, expected, request: &str| AuthCommand::ForwardingConfigure {
        token: f.token.clone(),
        expected_generation: expected,
        request_id: request.into(),
        policy: value,
    };
    assert_eq!(
        f.request(command(advanced.clone(), 0, REQUEST)).await["generation"],
        1
    );
    let read = f
        .request(AuthCommand::ForwardingRules {
            token: f.token.clone(),
        })
        .await;
    assert_eq!(read["rules"], advanced["rules"]);
    assert!(!read.to_string().contains("synthetic-query-secret"));
    assert_eq!(
        f.request(command(policy(false), 1, CHANGE)).await["error"],
        "denied"
    );
    let after = f
        .request(AuthCommand::ForwardingRules {
            token: f.token.clone(),
        })
        .await;
    assert_eq!(after, read);
    let mut clear = policy(false);
    clear["rules_revision"] = 2.into();
    assert_eq!(f.request(command(clear, 1, CHANGE)).await["generation"], 2);
    assert_eq!(
        f.request(AuthCommand::ForwardingRules {
            token: f.token.clone()
        })
        .await["rules"][0]["share"],
        "notice"
    );
}

#[tokio::test]
async fn actual_owner_default_off_reads_do_not_create_files_or_claim_process_stopped() {
    let f = Fixture::new();
    let path = f.state.path().join("forwarding");
    assert!(!path.exists());
    for command in [
        AuthCommand::ForwardingTestRequest {
            token: f.token.clone(),
            request_id: REQUEST.into(),
        },
        AuthCommand::ForwardingRequest {
            token: f.token.clone(),
            request_id: REQUEST.into(),
        },
        AuthCommand::ForwardingStatus {
            token: f.token.clone(),
        },
        AuthCommand::ForwardingRules {
            token: f.token.clone(),
        },
        AuthCommand::ForwardingReceipts {
            token: f.token.clone(),
            after: "0".into(),
            limit: 32,
        },
        AuthCommand::ForwardingRecentReceipts {
            token: f.token.clone(),
            before: None,
            limit: 16,
        },
    ] {
        let result = f.request(command).await;
        assert!(result.get("error").is_none());
    }
    let status = f
        .request(AuthCommand::ForwardingStatus {
            token: f.token.clone(),
        })
        .await;
    assert_eq!(status["enabled"], false);
    assert_eq!(status["configured"], false);
    assert_eq!(status["generation"], 0);
    assert_eq!(status["delivery_api"], false);
    assert_eq!(status["process_state_verified"], false);
    assert!(!path.exists());
    assert_eq!(
        rpc(f.auth.clone(), None, f.configure(0, REQUEST, true)).await["error"],
        "denied"
    );
    assert!(!path.exists());
}

#[tokio::test]
async fn actual_core_ipc_persists_rules_redacts_secrets_and_retries_without_skipping_new_sms() {
    let f = Fixture::new();
    f.incoming("before-enable");
    let baseline = f.store.handle().inbox_event_head().unwrap();
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["generation"],
        1
    );
    f.incoming("after-enable");
    // A real new inbox event arrived between an applied configure and a lost
    // reply retry. Replaying that intent must neither fail nor skip the event.
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["generation"],
        1
    );
    {
        let mut state = f.control.0.lock().unwrap();
        let q = state.queue.as_mut().unwrap();
        let cursor = q.event_cursor().unwrap();
        assert_eq!(cursor.db_epoch, baseline.db_epoch);
        assert_eq!(cursor.seq, baseline.seq);
        assert_eq!(
            q.capture_current(&f.auth.lock().unwrap(), &f.store.handle(), 1)
                .unwrap(),
            1
        );
    }
    let rules = f
        .request(AuthCommand::ForwardingRules {
            token: f.token.clone(),
        })
        .await;
    let encoded = rules.to_string();
    for secret in [
        "path-secret",
        "synthetic-query-secret",
        "synthetic-bearer-secret",
        "synthetic private body",
    ] {
        assert!(!encoded.contains(secret));
    }
    assert_eq!(rules["targets"][0]["kind"], "webhook");
    assert_eq!(rules["targets"][0]["credentials_redacted"], true);
    let page = f
        .request(AuthCommand::ForwardingReceipts {
            token: f.token.clone(),
            after: "0".into(),
            limit: 32,
        })
        .await;
    assert_eq!(page["receipts"].as_array().unwrap().len(), 1);
    assert_eq!(page["receipts"][0]["state"], "queued");
    assert_eq!(page["receipts"][0]["synthetic"], false);
    assert!(page["receipts"][0].as_object().unwrap().keys().all(|key| [
        "seq",
        "id",
        "message_id",
        "target_id",
        "rule_id",
        "generation",
        "state",
        "synthetic"
    ]
    .contains(&key.as_str())));
    for secret in [
        "synthetic private body",
        "synthetic-bearer-secret",
        "synthetic-query-secret",
        "path-secret",
    ] {
        assert!(!page.to_string().contains(secret));
    }
    assert_eq!(
        f.request(f.configure(0, REQUEST, false)).await["error"],
        "denied"
    );
    assert_eq!(
        f.request(f.configure(0, CHANGE, true)).await["error"],
        "denied"
    );
    assert_eq!(
        f.request(AuthCommand::ForwardingStatus {
            token: f.token.clone()
        })
        .await["generation"],
        1
    );
}

#[tokio::test]
async fn disabling_via_actual_ipc_revokes_inflight_and_restart_preserves_unknown_and_credentials() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    f.incoming("synthetic one");
    let claim = {
        let a = f.auth.lock().unwrap();
        let mut state = f.control.0.lock().unwrap();
        let q = state.queue.as_mut().unwrap();
        q.capture_current(&a, &f.store.handle(), 1).unwrap();
        q.claim_current(&a, &f.store.handle(), 1).unwrap().unwrap()
    };
    f.incoming("synthetic two");
    {
        let a = f.auth.lock().unwrap();
        let mut state = f.control.0.lock().unwrap();
        state
            .queue
            .as_mut()
            .unwrap()
            .capture_current(&a, &f.store.handle(), 1)
            .unwrap();
    }
    let disabled = f.request(f.configure(1, CHANGE, false)).await;
    assert_eq!(disabled["generation"], 2);
    assert_eq!(disabled["enabled"], false);
    assert_eq!(disabled["queued"], 0);
    assert_eq!(disabled["in_flight"], 0);
    assert_eq!(disabled["unknown"], 1);
    assert_eq!(disabled["process_state_verified"], false);
    assert!(f
        .control
        .0
        .lock()
        .unwrap()
        .queue
        .as_mut()
        .unwrap()
        .finish(
            &Binding::from_owner(&mut f.auth.lock().unwrap(), &f.token).unwrap(),
            &claim,
            rustsimhub_forwarder::State::Confirmed
        )
        .is_err());
    let pruned = f
        .request(AuthCommand::ForwardingPrune {
            token: f.token.clone(),
            generation: 2,
            through: i64::MAX.to_string(),
        })
        .await;
    assert_eq!(pruned["pruned"], 1);
    f.control.0.lock().unwrap().queue = None;
    let next = Controller::new(f.state.path(), f.store.handle());
    let status = rpc(
        f.auth.clone(),
        Some(next.clone()),
        AuthCommand::ForwardingStatus {
            token: f.token.clone(),
        },
    )
    .await;
    assert_eq!(status["generation"], 2);
    assert_eq!(status["unknown"], 1);
    let rules = rpc(
        f.auth.clone(),
        Some(next),
        AuthCommand::ForwardingRules {
            token: f.token.clone(),
        },
    )
    .await;
    assert_eq!(rules["targets"].as_array().unwrap().len(), 1);
    assert!(!rules.to_string().contains("secret"));
}

#[tokio::test]
async fn even_privileged_signed_paired_client_cannot_read_or_configure_forwarding() {
    let f = Fixture::new();
    let token = delegated(&f);
    for token in [token, "0".repeat(64)] {
        for command in [
            AuthCommand::ForwardingTest {
                token: token.clone(),
                expected_generation: 1,
                request_id: CHANGE.into(),
                target_id: TARGET.into(),
            },
            AuthCommand::ForwardingTestRequest {
                token: token.clone(),
                request_id: CHANGE.into(),
            },
            AuthCommand::ForwardingRequest {
                token: token.clone(),
                request_id: REQUEST.into(),
            },
            AuthCommand::SetForwardingEnabled {
                token: token.clone(),
                expected_generation: 0,
                request_id: REQUEST.into(),
                enabled: true,
            },
            AuthCommand::ForwardingStatus {
                token: token.clone(),
            },
            AuthCommand::ForwardingRules {
                token: token.clone(),
            },
            AuthCommand::ForwardingConfigure {
                token: token.clone(),
                expected_generation: 0,
                request_id: REQUEST.into(),
                policy: policy(true),
            },
            AuthCommand::ForwardingReceipts {
                token: token.clone(),
                after: "0".into(),
                limit: 32,
            },
            AuthCommand::ForwardingPrune {
                token,
                generation: 1,
                through: "1".into(),
            },
        ] {
            assert_eq!(f.request(command).await["error"], "denied");
        }
    }
    assert!(!f.state.path().join("forwarding").exists());
}
#[tokio::test]
async fn owner_edits_keep_credentials_inside_core_and_use_exact_durable_receipts() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    let mut edit = policy(true);
    edit["targets"][0]["destination"] = json!({"kind":"keep"});
    edit["rules"][0]["body_contains"] = "keep-message".into();
    let command = || AuthCommand::ForwardingConfigure {
        token: f.token.clone(),
        expected_generation: 1,
        request_id: CHANGE.into(),
        policy: edit.clone(),
    };
    assert_eq!(f.request(command()).await["generation"], 2);
    assert_eq!(f.request(command()).await["generation"], 2); // Lost reply retry, same resolved secrets.
    let receipt = f
        .request(AuthCommand::ForwardingRequest {
            token: f.token.clone(),
            request_id: CHANGE.into(),
        })
        .await;
    assert_eq!(receipt["known"], true);
    assert_eq!(receipt["applied_generation"], 2);
    assert!(!receipt.to_string().contains("synthetic-query-secret"));
    let view = f
        .request(AuthCommand::ForwardingRules {
            token: f.token.clone(),
        })
        .await;
    assert_eq!(view["generation"], 2);
    assert!(!view.to_string().contains("synthetic-bearer-secret"));
    f.incoming("keep-message");
    let mut a = f.auth.lock().unwrap();
    let b = Binding::from_owner(&mut a, &f.token).unwrap();
    let mut s = f.control.0.lock().unwrap();
    let q = s.queue.as_mut().unwrap();
    q.capture_current(&a, &f.store.handle(), 2).unwrap();
    let claim = q.claim_current(&a, &f.store.handle(), 2).unwrap().unwrap();
    assert_eq!(
        claim.https_request().unwrap().url.expose(),
        "https://example.invalid/path-secret?secret=synthetic-query-secret"
    );
    assert_eq!(
        claim
            .https_request()
            .unwrap()
            .bearer
            .as_ref()
            .unwrap()
            .expose(),
        "synthetic-bearer-secret"
    );
    q.finish(&b, &claim, rustsimhub_forwarder::State::Unknown)
        .unwrap();
}
#[tokio::test]
async fn keep_requires_existing_target_and_absent_receipt_does_not_claim_never_applied() {
    let f = Fixture::new();
    let status = f
        .request(AuthCommand::ForwardingStatus {
            token: f.token.clone(),
        })
        .await;
    assert_eq!(status["owner_session_management"], true);
    let absent = f
        .request(AuthCommand::ForwardingRequest {
            token: f.token.clone(),
            request_id: REQUEST.into(),
        })
        .await;
    assert_eq!(absent["known"], false);
    assert_eq!(absent["not_found_is_not_proof"], true);
    assert!(!f.state.path().join("forwarding").exists());
    for destination in [
        json!({"kind":"keep"}),
        json!({"kind":"keep","url":"https://example.invalid/unexpected"}),
    ] {
        let mut edit = policy(false);
        edit["targets"][0]["destination"] = destination;
        assert_eq!(
            f.request(AuthCommand::ForwardingConfigure {
                token: f.token.clone(),
                expected_generation: 0,
                request_id: REQUEST.into(),
                policy: edit
            })
            .await["error"],
            "denied"
        );
        assert!(!f.state.path().join("forwarding").exists());
    }
    f.request(f.configure(0, REQUEST, true)).await;
    let before = f
        .request(AuthCommand::ForwardingRules {
            token: f.token.clone(),
        })
        .await;
    let mut extra = policy(true);
    extra["targets"][0]["destination"] =
        json!({"kind":"keep","url":"https://example.invalid/unexpected"});
    assert_eq!(
        f.request(AuthCommand::ForwardingConfigure {
            token: f.token.clone(),
            expected_generation: 1,
            request_id: CHANGE.into(),
            policy: extra
        })
        .await["error"],
        "denied"
    );
    let mut edit = policy(true);
    edit["targets"][0]["id"] = "55555555-5555-4555-8555-555555555555".into();
    edit["targets"][0]["destination"] = json!({"kind":"keep"});
    assert_eq!(
        f.request(AuthCommand::ForwardingConfigure {
            token: f.token.clone(),
            expected_generation: 1,
            request_id: CHANGE.into(),
            policy: edit
        })
        .await["error"],
        "denied"
    );
    assert_eq!(
        f.request(AuthCommand::ForwardingRules {
            token: f.token.clone()
        })
        .await,
        before
    );
    let bad = json!({"protocol":2,"id":"id","command":{"op":"forwarding_request","token":"a".repeat(64),"request_id":"bad"}});
    assert!(rustsimhub_wire::parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
}
pub(super) fn delegated(f: &Fixture) -> String {
    let mut a = f.auth.lock().unwrap();
    let key = SigningKey::from_bytes(&[127; 32]);
    let scopes = [Scope::SmsRead, Scope::SystemManage, Scope::ClientsManage];
    a.open_pairing(&f.token).unwrap();
    let c = a
        .pairing_challenge(key.verifying_key().to_bytes(), Kind::Client, &scopes)
        .unwrap();
    let id = a
        .pairing_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap();
    a.approve(
        &f.token,
        &id,
        key.verifying_key().to_bytes(),
        Kind::Client,
        &scopes,
    )
    .unwrap();
    login(&mut a, &key)
}

#[tokio::test]
async fn stale_or_invalid_config_and_unsafe_path_cannot_create_or_adopt_outbox() {
    let f = Fixture::new();
    assert_eq!(
        f.request(f.configure(7, REQUEST, true)).await["error"],
        "denied"
    );
    let mut bad = policy(true);
    bad["targets"][0]["destination"]["url"] = "http://example.invalid/unsafe".into();
    assert_eq!(
        f.request(AuthCommand::ForwardingConfigure {
            token: f.token.clone(),
            expected_generation: 0,
            request_id: REQUEST.into(),
            policy: bad
        })
        .await["error"],
        "denied"
    );
    assert!(!f.state.path().join("forwarding").exists());
    let foreign = dir();
    symlink(foreign.path(), f.state.path().join("forwarding")).unwrap();
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["error"],
        "denied"
    );
    assert_eq!(fs::read_dir(foreign.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn actual_owner_generation_change_never_adopts_previous_outbox_even_after_reopen() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    let db = rusqlite::Connection::open(f.state.path().join("store.sqlite3")).unwrap();
    db.execute(
        "UPDATE principals SET generation=generation+1 WHERE kind='owner'",
        [],
    )
    .unwrap();
    // New real login at the new generation (old bearer is no longer valid).
    let token = login(
        &mut f.auth.lock().unwrap(),
        &SigningKey::from_bytes(&[126; 32]),
    );
    assert_eq!(
        f.request(AuthCommand::ForwardingStatus {
            token: token.clone()
        })
        .await["error"],
        "denied"
    );
    f.control.0.lock().unwrap().queue = None;
    let control = Controller::new(f.state.path(), f.store.handle());
    assert_eq!(
        rpc(
            f.auth.clone(),
            Some(control),
            AuthCommand::ForwardingConfigure {
                token,
                expected_generation: 0,
                request_id: CHANGE.into(),
                policy: policy(false)
            }
        )
        .await["error"],
        "denied"
    );
    let q = rusqlite::Connection::open(f.state.path().join("forwarding/outbox.sqlite3")).unwrap();
    assert_eq!(
        q.query_row("SELECT generation FROM meta", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn sqlite_abort_during_actual_configure_is_not_reported_as_applied_and_retry_is_safe() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    let q = rusqlite::Connection::open(f.state.path().join("forwarding/outbox.sqlite3")).unwrap();
    q.execute_batch("CREATE TRIGGER injected_failure BEFORE UPDATE ON meta BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;").unwrap();
    assert_eq!(
        f.request(f.configure(1, CHANGE, false)).await["error"],
        "denied"
    );
    assert_eq!(
        f.request(AuthCommand::ForwardingStatus {
            token: f.token.clone()
        })
        .await["generation"],
        1
    );
    q.execute_batch("DROP TRIGGER injected_failure;").unwrap();
    assert_eq!(
        f.request(f.configure(1, CHANGE, false)).await["generation"],
        2
    );
}

#[tokio::test]
async fn master_switch_preserves_secret_targets_and_only_captures_messages_after_reenable() {
    let f = Fixture::new();
    let switch = |expected, request: &str, enabled| AuthCommand::SetForwardingEnabled {
        token: f.token.clone(),
        expected_generation: expected,
        request_id: request.into(),
        enabled,
    };
    assert_eq!(f.request(switch(0, REQUEST, true)).await["error"], "denied");
    assert!(!f.state.path().join("forwarding").exists());
    f.request(f.configure(0, REQUEST, true)).await;
    assert_eq!(f.request(switch(1, CHANGE, false)).await["generation"], 2);
    f.incoming("while disabled");
    let reenable = "55555555-5555-4555-8555-555555555555";
    assert_eq!(f.request(switch(2, reenable, true)).await["generation"], 3);
    let baseline = f.store.handle().inbox_event_head().unwrap();
    f.incoming("after reenable");
    assert_eq!(f.request(switch(2, reenable, true)).await["generation"], 3);
    let a = f.auth.lock().unwrap();
    let mut m = f.control.0.lock().unwrap();
    let q = m.queue.as_mut().unwrap();
    assert_eq!(q.event_cursor().unwrap().seq, baseline.seq);
    assert_eq!(q.capture_current(&a, &f.store.handle(), 3).unwrap(), 1);
    let claim = q.claim_current(&a, &f.store.handle(), 3).unwrap().unwrap();
    assert_eq!(
        claim
            .https_request()
            .unwrap()
            .bearer
            .as_ref()
            .unwrap()
            .expose(),
        "synthetic-bearer-secret"
    );
}

#[tokio::test]
async fn disabled_producers_do_not_touch_an_unavailable_sms_event_source() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, false)).await;
    let connection = rusqlite::Connection::open(f.state.path().join("store.sqlite3")).unwrap();
    connection
        .execute_batch("DROP TABLE inbox_events;")
        .unwrap();
    let reader = f.store.handle();
    assert!(reader.inbox_event_head().is_err());
    let auth = f.auth.lock().unwrap();
    let mut management = f.control.0.lock().unwrap();
    let q = management.queue.as_mut().unwrap();
    let before = q.event_cursor().unwrap();
    assert!(matches!(
        q.capture_current(&auth, &reader, 1),
        Err(rustsimhub_forwarder::Error::Disabled)
    ));
    assert!(matches!(
        q.claim_current(&auth, &reader, 1),
        Err(rustsimhub_forwarder::Error::Disabled)
    ));
    let after = q.event_cursor().unwrap();
    assert_eq!((after.db_epoch, after.seq), (before.db_epoch, before.seq));
    assert_eq!(q.status().unwrap().queued, 0);
}

#[tokio::test]
async fn repeated_switches_and_queue_reopens_never_forward_disabled_backlogs_or_old_claims() {
    let f = Fixture::new();
    let binding = Binding::from_owner(&mut f.auth.lock().unwrap(), &f.token).unwrap();
    let switch = |expected, request: &str, enabled| AuthCommand::SetForwardingEnabled {
        token: f.token.clone(),
        expected_generation: expected,
        request_id: request.into(),
        enabled,
    };
    f.request(f.configure(0, REQUEST, true)).await;
    let mut generation = 1;
    for cycle in 0..3 {
        f.incoming(&format!("inflight-{cycle}"));
        let old_claim = {
            let auth = f.auth.lock().unwrap();
            let mut m = f.control.0.lock().unwrap();
            let q = m.queue.as_mut().unwrap();
            assert_eq!(
                q.capture_current(&auth, &f.store.handle(), generation)
                    .unwrap(),
                1
            );
            q.claim_current(&auth, &f.store.handle(), generation)
                .unwrap()
                .unwrap()
        };
        f.incoming(&format!("unclaimed-{cycle}"));
        {
            let auth = f.auth.lock().unwrap();
            let mut m = f.control.0.lock().unwrap();
            assert_eq!(
                m.queue
                    .as_mut()
                    .unwrap()
                    .capture_current(&auth, &f.store.handle(), generation)
                    .unwrap(),
                1
            );
        }
        let disable = format!("77777777-7777-4777-8777-{:012}", cycle * 2 + 1);
        let closed = f.request(switch(generation, &disable, false)).await;
        generation += 1;
        assert_eq!(closed["generation"], generation);
        assert_eq!(closed["queued"], 0);
        assert_eq!(closed["unknown"], cycle + 1);
        let stopped_cursor = {
            f.control
                .0
                .lock()
                .unwrap()
                .queue
                .as_ref()
                .unwrap()
                .event_cursor()
                .unwrap()
        };
        for i in 0..65 {
            f.incoming(&format!("disabled-{cycle}-{i}"));
        }
        {
            let auth = f.auth.lock().unwrap();
            let mut m = f.control.0.lock().unwrap();
            // Close the actual DB/file lock and reopen it, without changing Auth/SIM.
            drop(m.queue.take());
            m.queue = Some(Queue::open(&m.directory, binding.clone()).unwrap());
            let q = m.queue.as_mut().unwrap();
            assert!(!q.status().unwrap().enabled);
            let after = q.event_cursor().unwrap();
            assert_eq!(
                (after.db_epoch, after.seq),
                (stopped_cursor.db_epoch, stopped_cursor.seq)
            );
            assert!(matches!(
                q.capture_current(&auth, &f.store.handle(), generation),
                Err(rustsimhub_forwarder::Error::Disabled)
            ));
            let current_binding = binding.clone();
            assert!(q
                .finish(
                    &current_binding,
                    &old_claim,
                    rustsimhub_forwarder::State::Confirmed
                )
                .is_err());
        }
        let baseline = f.store.handle().inbox_event_head().unwrap();
        let enable = format!("77777777-7777-4777-8777-{:012}", cycle * 2 + 2);
        assert_eq!(
            f.request(switch(generation, &enable, true)).await["generation"],
            generation + 1
        );
        generation += 1;
        f.incoming(&format!("after-reenable-{cycle}"));
        let expected = f
            .store
            .handle()
            .inbox_events(Some(baseline.clone()), 32)
            .unwrap()
            .events
            .into_iter()
            .find(|e| e.kind == "sms_received")
            .unwrap()
            .sms_id
            .unwrap();
        // A lost-reply replay must preserve the original start point.
        assert_eq!(
            f.request(switch(generation - 1, &enable, true)).await["generation"],
            generation
        );
        let auth = f.auth.lock().unwrap();
        let mut m = f.control.0.lock().unwrap();
        let q = m.queue.as_mut().unwrap();
        let after = q.event_cursor().unwrap();
        assert_eq!(
            (after.db_epoch, after.seq),
            (baseline.db_epoch, baseline.seq)
        );
        assert_eq!(
            q.capture_current(&auth, &f.store.handle(), generation)
                .unwrap(),
            1
        );
        let claim = q
            .claim_current(&auth, &f.store.handle(), generation)
            .unwrap()
            .unwrap();
        let sent: Value =
            serde_json::from_str(claim.https_request().unwrap().body.expose()).unwrap();
        assert_eq!(sent["message_id"], expected);
        q.finish(&binding, &claim, rustsimhub_forwarder::State::Confirmed)
            .unwrap();
        assert!(q
            .claim_current(&auth, &f.store.handle(), generation)
            .unwrap()
            .is_none());
        assert_eq!(q.status().unwrap().unknown, cycle as usize + 1);
    }
}

#[test]
fn management_wire_rejects_overflow_noncanonical_sequence_unknown_fields_and_missing_consent() {
    let good = json!({"protocol":2,"id":"id","command":{"op":"forwarding_configure",
        "token":"0".repeat(64),"expected_generation":0,"request_id":REQUEST,"policy":policy(true)}});
    assert!(rustsimhub_wire::parse_auth_request(&serde_json::to_vec(&good).unwrap()).is_ok());
    for (key, value) in [
        ("request_id", json!("A".repeat(36))),
        ("expected_generation", json!(u64::MAX)),
        ("policy", json!([])),
        ("owner", json!(true)),
    ] {
        let mut bad = good.clone();
        bad["command"][key] = value;
        assert!(rustsimhub_wire::parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
    }
    for after in ["-1", "+1", "01", "9223372036854775808"] {
        let request = json!({"protocol":2,"id":"id","command":{"op":"forwarding_receipts",
            "token":"0".repeat(64),"after":after,"limit":32}});
        assert!(
            rustsimhub_wire::parse_auth_request(&serde_json::to_vec(&request).unwrap()).is_err()
        );
    }
}

#[tokio::test]
async fn synthetic_owner_test_uses_no_inbox_message_and_exact_receipt_never_resubmits() {
    let f = Fixture::new();
    let command = || AuthCommand::ForwardingTest {
        token: f.token.clone(),
        expected_generation: 1,
        request_id: CHANGE.into(),
        target_id: TARGET.into(),
    };
    assert_eq!(f.request(command()).await["error"], "denied");
    assert!(!f.state.path().join("forwarding").exists());
    f.request(f.configure(0, REQUEST, true)).await;
    let before = f.store.handle().inbox_event_head().unwrap();
    let result = f.request(command()).await;
    assert_eq!(result["accepted"], true);
    assert_eq!(result["receipt"]["synthetic"], true);
    assert_eq!(result["receipt"]["state"], "queued");
    assert_eq!(f.request(command()).await["receipt"], result["receipt"]);
    {
        let mut state = f.control.0.lock().unwrap();
        let q = state.queue.as_mut().unwrap();
        assert_eq!(q.event_cursor().unwrap().seq, before.seq);
        assert_eq!(q.receipts(0, 32).unwrap().len(), 1);
        let auth = f.auth.lock().unwrap();
        let claim = q
            .claim_current(&auth, &f.store.handle(), 1)
            .unwrap()
            .unwrap();
        q.check_current_claim(&auth, &f.store.handle(), &claim)
            .unwrap();
        let body: Value =
            serde_json::from_str(claim.https_request().unwrap().body.expose()).unwrap();
        assert_eq!(body["event"], "forwarding_test");
        q.finish(
            &q.current_binding(&auth).unwrap(),
            &claim,
            rustsimhub_forwarder::State::Unknown,
        )
        .unwrap();
    }
    let receipt = f
        .request(AuthCommand::ForwardingTestRequest {
            token: f.token.clone(),
            request_id: CHANGE.into(),
        })
        .await;
    assert_eq!(receipt["known"], true);
    assert_eq!(receipt["receipt"]["state"], "unknown");
    assert_eq!(f.request(command()).await["receipt"]["state"], "unknown");
    assert_eq!(f.store.handle().inbox_event_head().unwrap().seq, before.seq);
    assert_eq!(
        f.request(AuthCommand::ForwardingTestRequest {
            token: f.token.clone(),
            request_id: RULE.into()
        })
        .await["not_found_is_not_proof"],
        true
    );
}

#[tokio::test]
async fn synthetic_test_rejects_unready_sim_and_unknown_target_without_queueing() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    let command = |target: &str| AuthCommand::ForwardingTest {
        token: f.token.clone(),
        expected_generation: 1,
        request_id: CHANGE.into(),
        target_id: target.into(),
    };
    assert_eq!(f.request(command(RULE)).await["error"], "denied");
    f.store
        .handle()
        .observe_line(LineObservation {
            backend: "synthetic modem".into(),
            fingerprint: Some([19; 32]),
            status: LineStatus::Observing,
        })
        .unwrap();
    assert_eq!(f.request(command(TARGET)).await["error"], "denied");
    assert!(f
        .control
        .0
        .lock()
        .unwrap()
        .queue
        .as_ref()
        .unwrap()
        .receipts(0, 32)
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn an_unopened_disabled_outbox_has_a_health_lease_without_queue_recovery() {
    let f = Fixture::new();
    assert_eq!(
        f.request(f.configure(0, REQUEST, false)).await["enabled"],
        false
    );
    let directory = f.state.path().join("forwarding");
    let database = directory.join("outbox.sqlite3");
    drop(f.control.0.lock().unwrap().queue.take());
    let original = fs::read(&database).unwrap();
    let mut auth = f.auth.lock().unwrap();
    let binding = rustsimhub_forwarder::Binding::from_owner(&mut auth, &f.token).unwrap();
    f.control
        .health_locked(&auth, &mut |forwarding| {
            assert!(forwarding.queue_owned);
            assert_eq!(forwarding.admitted_generation, None);
            assert!(Queue::open(&directory, binding.clone()).is_err());
            let lease = auth
                .update_health_lease(
                    std::time::Instant::now() + std::time::Duration::from_secs(1),
                    forwarding.queue_owned,
                )
                .unwrap();
            assert_eq!(
                lease.snapshot().forwarding.schema,
                Some(rustsimhub_forwarder::OUTBOX_CURRENT_FORMAT as u32)
            );
            assert!(!lease.snapshot().forwarding.enabled);
            lease.revalidate().unwrap();
            lease.release().unwrap();
            Ok(())
        })
        .unwrap();
    assert!(f.control.0.lock().unwrap().queue.is_none());
    assert!(fs::read(&database).unwrap() == original);
    let writer = Queue::open(&directory, binding).unwrap();
    assert!(f
        .control
        .health_locked(&auth, &mut |_| panic!("writer unavailable"))
        .is_err());
    drop(writer);
}

#[tokio::test]
async fn prepaid_notices_use_the_current_queue_and_cancel_only_stale_daily_jobs() {
    let f = Fixture::new();
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["generation"],
        1
    );
    let before = f.store.handle().inbox_event_head().unwrap();
    let auth = f.auth.lock().unwrap();
    let daily = "prepaid-daily:1122334455667788:2026-06-15";
    let reset = format!("prepaid-reset:1122334455667788:manual:{CHANGE}");
    let send = |key: &str, kind: &str| {
        f.control
            .enqueue_prepaid_notice(&auth, TARGET, key, f.line, "提醒", "本次重新计时", kind)
            .unwrap()
    };
    let id = send(daily, "prepaid_activation_daily_reminder");
    assert_eq!(send(daily, "prepaid_activation_daily_reminder"), id);
    let renewed = send(&reset, "prepaid_activation_reset");
    assert_eq!(send(&reset, "prepaid_activation_reset"), renewed);
    f.control
        .cancel_prepaid_notices(&auth, "prepaid-daily:1122334455667788:");
    let mut state = f.control.0.lock().unwrap();
    let q = state.queue.as_mut().unwrap();
    let receipts = q.receipts(0, 32).unwrap();
    assert_eq!(receipts.len(), 2);
    assert!(receipts.iter().all(|r| r.notice && r.message_id == r.id));
    assert_eq!(receipts[0].state, rustsimhub_forwarder::State::Cancelled);
    let claim = q
        .claim_current(&auth, &f.store.handle(), 1)
        .unwrap()
        .unwrap();
    q.check_current_claim(&auth, &f.store.handle(), &claim)
        .unwrap();
    assert_eq!(claim.id, renewed);
    let body: Value = serde_json::from_str(claim.https_request().unwrap().body.expose()).unwrap();
    assert_eq!(body["event"], "prepaid_activation_reset");
    assert_eq!(body["text"], "本次重新计时");
    q.finish(
        &q.current_binding(&auth).unwrap(),
        &claim,
        rustsimhub_forwarder::State::Confirmed,
    )
    .unwrap();
    assert_eq!(q.status().unwrap().queued, 0);
    assert_eq!(q.event_cursor().unwrap().seq, before.seq);
}

#[tokio::test]
async fn prepaid_bot_notices_keep_the_advertised_keyword_for_both_reminder_types() {
    use crate::prepaid::{
        apply_manual_reset, due_daily_reminder, sim_id_hex, CivilDate, Mode, SimConfig, StoreFile,
    };
    let mut store = StoreFile::default();
    let sim = sim_id_hex(&[19; 32]);
    store.sims.insert(
        sim.clone(),
        SimConfig {
            enabled: true,
            alias: "旅行卡".into(),
            mode: Mode::Days { days: 180 },
            last_activity_date: Some("2026-01-01".into()),
            timezone_offset_minutes: 480,
            target_id: Some(TARGET.into()),
            ..SimConfig::default()
        },
    );
    let now = CivilDate::parse("2026-06-15").unwrap().to_days() * 86400;
    let (_, daily) = due_daily_reminder(&store, &sim, now).unwrap();
    let reset = apply_manual_reset(&mut store, &sim, CHANGE, None, now)
        .unwrap()
        .unwrap();
    assert!(daily.text.contains("剩余天数：15 天"));
    assert!(reset.text.contains("2026-12-12"));
    for destination in [
        json!({"kind":"dingtalk","access_token":"example_token_00000001","secret":"example_secret_00000001"}),
        json!({"kind":"wecom","key":"example_token_00000002"}),
        json!({"kind":"feishu","hook":"example_token_00000003","secret":"example_secret_00000003"}),
    ] {
        let f = Fixture::new();
        let mut edit = policy(true);
        edit["targets"][0]["destination"] = destination.clone();
        let command = AuthCommand::ForwardingConfigure {
            token: f.token.clone(),
            expected_generation: 0,
            request_id: REQUEST.into(),
            policy: edit,
        };
        assert_eq!(f.request(command).await["generation"], 1);
        let auth = f.auth.lock().unwrap();
        for notice in [&daily, &reset] {
            let id = f
                .control
                .enqueue_prepaid_notice(
                    &auth,
                    &notice.target_id,
                    &notice.dedup_key,
                    f.line,
                    &notice.title,
                    &notice.text,
                    &notice.event,
                )
                .unwrap();
            let mut state = f.control.0.lock().unwrap();
            let q = state.queue.as_mut().unwrap();
            let claim = q
                .claim_current(&auth, &f.store.handle(), 1)
                .unwrap()
                .unwrap();
            q.check_current_claim(&auth, &f.store.handle(), &claim)
                .unwrap();
            assert_eq!(claim.id, id);
            let request = claim.https_request().unwrap();
            let body: Value = serde_json::from_str(request.body.expose()).unwrap();
            let text = match destination["kind"].as_str().unwrap() {
                "feishu" => {
                    assert!(body["sign"].is_string());
                    assert!(body["timestamp"].is_string());
                    &body["content"]["text"]
                }
                _ => {
                    assert_eq!(body["msgtype"], "text");
                    &body["text"]["content"]
                }
            };
            assert_eq!(
                text,
                &format!("RustSimHub {}\n{}", notice.title, notice.text)
            );
            assert!(!request.body.expose().contains(&sim[..16]));
            q.finish(
                &q.current_binding(&auth).unwrap(),
                &claim,
                rustsimhub_forwarder::State::Confirmed,
            )
            .unwrap();
        }
    }
}

#[tokio::test]
async fn an_outage_leaves_only_todays_prepaid_reminder_and_none_after_expiry() {
    use crate::prepaid::{sim_id_hex, CivilDate, Mode, SimConfig, TestScheduler};
    use rustsimhub_forwarder::State;
    let f = Fixture::new();
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["generation"],
        1
    );
    let h = f.store.handle();
    let (_, _, card) = h.current_sim_fingerprint().unwrap();
    let scheduler = TestScheduler::new(
        &f.state.path().join("prepaid.json"),
        &sim_id_hex(&card.unwrap()),
        SimConfig {
            enabled: true,
            mode: Mode::Days { days: 30 },
            last_activity_date: Some("2026-06-01".into()),
            target_id: Some(TARGET.into()),
            ..SimConfig::default()
        },
    );
    let noon = |date: &str| CivilDate::parse(date).unwrap().to_days() * 86_400 + 4 * 3600;
    let states = || {
        let guard = f.control.0.lock().unwrap();
        let q = guard.queue.as_ref().unwrap();
        q.receipts(0, 32)
            .unwrap()
            .into_iter()
            .map(|r| r.state)
            .collect::<Vec<_>>()
    };
    // Deadline 2026-07-01. The queue cannot deliver anything for three days.
    for day in ["2026-06-20", "2026-06-21", "2026-06-22"] {
        for minute in 0..3 {
            scheduler.tick(&h, &f.auth, &f.control, noon(day) + minute * 60);
        }
    }
    assert_eq!(
        states(),
        [State::Cancelled, State::Cancelled, State::Queued]
    );
    // Offline until the deadline passes: nothing may still say "days left".
    scheduler.tick(&h, &f.auth, &f.control, noon("2026-07-01"));
    assert_eq!(states(), [State::Cancelled; 3]);
}

#[tokio::test]
async fn device_health_locates_faults_by_line_without_leaking_content() {
    let f = Fixture::new();
    let health = |window_minutes| AuthCommand::DeviceHealth {
        token: f.token.clone(),
        window_minutes,
    };
    let empty = f.request(health(None)).await;
    assert_eq!(empty["schema"], 1);
    assert_eq!(empty["trend"], Value::Null);
    assert_eq!(empty["line"], f.line.0);
    assert!(empty["notices"]
        .as_array()
        .unwrap()
        .iter()
        .all(|n| n["kind"] != "delivery"));
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["generation"],
        1
    );
    {
        let auth = f.auth.lock().unwrap();
        for (day, result) in [
            (1, rustsimhub_forwarder::State::Failed),
            (2, rustsimhub_forwarder::State::Failed),
            (3, rustsimhub_forwarder::State::Unknown),
        ] {
            f.control
                .enqueue_prepaid_notice(
                    &auth,
                    TARGET,
                    &format!("prepaid-daily:x:{day}"),
                    f.line,
                    "private title",
                    "private text",
                    "prepaid_activation_daily_reminder",
                )
                .unwrap();
            let mut state = f.control.0.lock().unwrap();
            let q = state.queue.as_mut().unwrap();
            let claim = q
                .claim_current(&auth, &f.store.handle(), 1)
                .unwrap()
                .unwrap();
            q.finish(&q.current_binding(&auth).unwrap(), &claim, result)
                .unwrap();
        }
    }
    let value = f.request(health(Some(1440))).await;
    let rows: Vec<_> = value["notices"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["kind"] == "delivery")
        .map(|n| (n["reason"].clone(), n["line"].clone(), n["value"].clone()))
        .collect();
    let line = json!(f.line.0);
    assert_eq!(
        rows,
        [
            (json!("unknown"), line.clone(), json!(1)),
            (json!("failed"), line, json!(2))
        ]
    );
    assert_eq!(value["trend"]["window_seconds"], 86_400);
    let text = value.to_string();
    for private in ["private", TARGET, RULE, "example_token"] {
        assert!(!text.contains(private), "{private}");
    }
    for wrong in [0, 61, u16::MAX] {
        assert_eq!(f.request(health(Some(wrong))).await["error"], "denied");
    }
}

#[tokio::test]
async fn prepaid_receipt_is_scoped_to_the_notice_card_and_channel() {
    use rustsimhub_forwarder::State;
    let f = Fixture::new();
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["generation"],
        1
    );
    let auth = f.auth.lock().unwrap();
    let prefix = "prepaid-daily:1122334455667788:";
    let enqueue = |day| {
        f.control
            .enqueue_prepaid_notice(
                &auth,
                TARGET,
                &format!("{prefix}2026-06-{day}"),
                f.line,
                "到期提醒",
                "剩余 15 天",
                "prepaid_activation_daily_reminder",
            )
            .unwrap()
    };
    let lookup = |id: &str, target: &str, card: &str| {
        f.control.notice_snapshot(&auth, Some((id, target, card)))
    };
    for (day, result) in [
        (15, State::Confirmed),
        (16, State::Failed),
        (17, State::Unknown),
    ] {
        let id = enqueue(day);
        assert_eq!(lookup(&id, TARGET, prefix).state, Some(State::Queued));
        assert_eq!(lookup(&id, CHANGE, prefix).state, None);
        assert_eq!(
            lookup(&id, TARGET, "prepaid-daily:1122334455667789:").state,
            None
        );
        assert_eq!(
            lookup(&id, TARGET, "prepaid-reset:1122334455667788:").state,
            None
        );
        assert_eq!(lookup(CHANGE, TARGET, prefix).state, None);
        let claim = {
            let mut guard = f.control.0.lock().unwrap();
            assert!(!lookup(&id, TARGET, prefix).available);
            guard
                .queue
                .as_mut()
                .unwrap()
                .claim_current(&auth, &f.store.handle(), 1)
                .unwrap()
                .unwrap()
        };
        assert_eq!(lookup(&id, TARGET, prefix).state, Some(State::InFlight));
        {
            let mut guard = f.control.0.lock().unwrap();
            let q = guard.queue.as_mut().unwrap();
            q.finish(&q.current_binding(&auth).unwrap(), &claim, result)
                .unwrap();
        }
        assert_eq!(lookup(&id, TARGET, prefix).state, Some(result));
        assert_eq!(lookup(&id, TARGET, prefix).state, Some(result));
    }
    let id = enqueue(18);
    f.control.cancel_prepaid_notices(&auth, prefix);
    assert_eq!(lookup(&id, TARGET, prefix).state, Some(State::Cancelled));
    assert_eq!(
        f.control
            .0
            .lock()
            .unwrap()
            .queue
            .as_ref()
            .unwrap()
            .receipts(0, 32)
            .unwrap()
            .len(),
        4
    );
}

#[tokio::test]
async fn prepaid_configure_cancellation_clears_reset_and_daily_without_affecting_other_jobs() {
    use crate::prepaid::{configure_notice_cancellation, Mode, SimConfig};
    use rustsimhub_forwarder::State;

    let f = Fixture::new();
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["generation"],
        1
    );
    let auth = f.auth.lock().unwrap();
    let sim_a = "1122334455667788";
    let sim_b = "99aabbccddeeff00";
    let daily_a = format!("prepaid-daily:{sim_a}:2026-06-20");
    let reset_a = format!("prepaid-reset:{sim_a}:manual:{CHANGE}");
    let daily_b = format!("prepaid-daily:{sim_b}:2026-06-20");

    let send = |key: &str, kind: &str| {
        f.control
            .enqueue_prepaid_notice(&auth, TARGET, key, f.line, "提醒", "预付费提醒", kind)
            .unwrap()
    };
    let daily_a_id = send(&daily_a, "prepaid_activation_daily_reminder");
    let reset_a_id = send(&reset_a, "prepaid_activation_reset");
    let daily_b_id = send(&daily_b, "prepaid_activation_daily_reminder");
    let daily_a_key = format!("prepaid-daily:{sim_a}:");
    let reset_a_key = format!("prepaid-reset:{sim_a}:");
    let daily_b_key = format!("prepaid-daily:{sim_b}:");
    let cancel_both = || {
        f.control
            .cancel_prepaid_config_notices(&auth, &daily_a_key, Some(&reset_a_key))
    };
    let snap = |id: &str, prefix: &str| {
        f.control
            .notice_snapshot(&auth, Some((id, TARGET, prefix)))
            .state
    };
    {
        let _busy = f.control.0.lock().unwrap();
        assert!(matches!(cancel_both(), Err(Error::Busy)));
    }
    let db = rusqlite::Connection::open(f.state.path().join("forwarding/outbox.sqlite3")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_reset BEFORE UPDATE ON jobs
         WHEN OLD.message_id LIKE 'prepaid-reset:%'
         BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;",
    )
    .unwrap();
    assert!(matches!(cancel_both(), Err(Error::Storage)));
    assert_eq!(snap(&daily_a_id, &daily_a_key), Some(State::Queued));
    assert_eq!(snap(&reset_a_id, &reset_a_key), Some(State::Queued));
    db.execute_batch("DROP TRIGGER reject_reset;").unwrap();

    let now = 1_781_913_600; // 2026-06-20 00:00:00 UTC
    let prev = SimConfig {
        enabled: true,
        mode: Mode::Days { days: 180 },
        last_activity_date: Some("2026-01-01".into()),
        target_id: Some(TARGET.into()),
        ..SimConfig::default()
    };
    let mut extended = prev.clone();
    extended.last_activity_date = Some("2026-06-20".into());
    let (clear_state, cancel_daily, cancel_reset) =
        configure_notice_cancellation(Some(&prev), &extended, now);
    assert!(!clear_state);
    assert!(cancel_daily);
    assert!(!cancel_reset);
    f.control
        .cancel_prepaid_config_notices(&auth, &daily_a_key, None)
        .unwrap();
    assert_eq!(snap(&daily_a_id, &daily_a_key), Some(State::Cancelled));
    assert_eq!(snap(&reset_a_id, &reset_a_key), Some(State::Queued));
    assert_eq!(snap(&daily_b_id, &daily_b_key), Some(State::Queued));

    let mut disabled = prev;
    disabled.enabled = false;
    let (clear_state, cancel_daily, cancel_reset) =
        configure_notice_cancellation(Some(&extended), &disabled, now);
    assert!(clear_state);
    assert!(cancel_daily);
    assert!(cancel_reset);
    cancel_both().unwrap();
    cancel_both().unwrap();
    assert_eq!(snap(&reset_a_id, &reset_a_key), Some(State::Cancelled));
    assert_eq!(snap(&daily_b_id, &daily_b_key), Some(State::Queued));
}

#[tokio::test]
async fn snapshot_rule_restore_uses_owner_generation_and_never_enables_delivery() {
    let f = Fixture::new();
    let first = f.request(f.configure(0, REQUEST, false)).await;
    assert_eq!(first["generation"], 1);
    let binding = Binding::from_owner(&mut f.auth.lock().unwrap(), &f.token).unwrap();
    let mut original: Policy = serde_json::from_value(policy(false)).unwrap();
    original.rules[0].sender_equals = Some("synthetic".into());
    let rules = rustsimhub_forwarder::RuleSnapshot::capture(&binding, &original).unwrap();
    let staged = f.state.path().join("restore-rules.json");
    rustsimhub_auth::write_private_new(&staged, &serde_json::to_vec(&rules).unwrap()).unwrap();
    let command = |generation| AuthCommand::ForwardingConfigure {
        token: f.token.clone(),
        expected_generation: generation,
        request_id: CHANGE.into(),
        policy: json!({"restore_snapshot":true}),
    };
    let stale = f.request(command(0)).await;
    assert_ne!(stale["generation"], 2);
    assert!(staged.is_file());
    let applied = f.request(command(1)).await;
    assert_eq!(applied["generation"], 2);
    assert_eq!(applied["enabled"], false);
    assert!(!staged.exists());
    assert!(!applied.to_string().contains("synthetic-bearer-secret"));
}
