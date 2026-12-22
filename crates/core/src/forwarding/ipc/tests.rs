// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::forwarding::tests::{wire_outcome, Fixture, CHANGE, REQUEST};
use rustsimhub_forwarder::{DeliveryOutcome, Failure, Fence, Stage};
use std::os::unix::fs::PermissionsExt;
use tokio::net::UnixListener;

fn token(value: &Value) -> Secret {
    Secret::new(value["lease"].as_str().unwrap().into())
}

#[tokio::test]
async fn old_root_cleanup_cannot_revoke_a_replacement_capability() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    let first = root(&f, wire::Command::Grant {}).await;
    root(&f, wire::Command::Revoke {}).await;
    let current = root(&f, wire::Command::Grant {}).await;
    let digest = |v: &Value| serde_json::from_value::<[u8; 32]>(v["lease_sha256"].clone()).unwrap();
    assert_ne!(digest(&first), digest(&current));
    let retired = root(
        &f,
        wire::Command::Retire {
            lease_sha256: digest(&first),
        },
    )
    .await;
    assert_eq!(retired["revoked"], false);
    let status = root(&f, wire::Command::State {}).await;
    assert_eq!(status["lease_sha256"], current["lease_sha256"]);
    assert!(status["binding_sha256"].is_array());
    assert_eq!(status["core_instance"], current["core_instance"]);
    root(
        &f,
        wire::Command::Retire {
            lease_sha256: digest(&current),
        },
    )
    .await;
    assert_eq!(
        root(&f, wire::Command::State {}).await["lease_active"],
        false
    );
}

#[tokio::test]
async fn busy_reply_precedes_claim_but_lost_claim_is_never_retry_later() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    f.incoming("admission contention");
    let lease = root(&f, wire::Command::Grant {}).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let auth = f.auth.clone();
    let c = f.control.clone();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        handle(&mut stream, auth, c, Route::Worker).await.unwrap();
    });
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let auth = f.auth.clone();
    let holder = std::thread::spawn(move || {
        let _guard = auth.lock().unwrap();
        ready_tx.send(()).unwrap();
        let _ = release_rx.recv_timeout(Duration::from_secs(5));
    });
    ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let result = wire::request(
        &path,
        rustix::process::geteuid().as_raw(),
        wire::Command::Acquire {
            lease: token(&lease),
        },
    )
    .await;
    release_tx.send(()).unwrap();
    holder.join().unwrap();
    server.await.unwrap();
    assert!(matches!(result, Err(rustsimhub_forwarder::Error::Busy)));
    let claim = worker(
        &f,
        wire::Command::Acquire {
            lease: token(&lease),
        },
    )
    .await
    .unwrap();
    assert!(
        !claim["claim"].is_null(),
        "contention must not consume the task"
    );
    assert!(matches!(
        worker(
            &f,
            wire::Command::Acquire {
                lease: token(&lease)
            }
        )
        .await,
        Err(Error::Forbidden)
    ));
}
async fn root(f: &Fixture, command: wire::Command) -> Value {
    f.control
        .private_request(f.auth.clone(), Route::Root, command)
        .await
        .unwrap()
}
async fn worker(f: &Fixture, command: wire::Command) -> Result<Value> {
    f.control
        .private_request(f.auth.clone(), Route::Worker, command)
        .await
}

#[tokio::test]
async fn root_grant_is_disabled_by_default_and_does_not_create_an_outbox() {
    let f = Fixture::new();
    let v = root(&f, wire::Command::State {}).await;
    assert_eq!(v["enabled"], false);
    assert_eq!(v["process_state_verified"], false);
    assert!(f
        .control
        .private_request(f.auth.clone(), Route::Root, wire::Command::Grant {})
        .await
        .is_err());
    assert!(!f.state.path().join("forwarding").exists());
    for route in [Route::Worker, Route::Browser] {
        assert!(f
            .control
            .private_request(f.auth.clone(), route, wire::Command::Grant {})
            .await
            .is_err());
        assert!(f
            .control
            .private_request(f.auth.clone(), route, wire::Command::State {})
            .await
            .is_err());
    }
}

#[tokio::test]
async fn real_auth_queue_grant_claim_staged_fence_and_receipt_are_single_use() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    f.incoming("worker new message");
    let lease = root(&f, wire::Command::Grant {}).await;
    assert!(f
        .control
        .private_request(f.auth.clone(), Route::Root, wire::Command::Grant {})
        .await
        .is_err());
    let claim: Claim = serde_json::from_value(
        worker(
            &f,
            wire::Command::Acquire {
                lease: token(&lease),
            },
        )
        .await
        .unwrap()["claim"]
            .take(),
    )
    .unwrap();
    assert!(worker(
        &f,
        wire::Command::Acquire {
            lease: token(&lease)
        }
    )
    .await
    .is_err());
    assert!(worker(
        &f,
        wire::Command::Finish {
            lease: token(&lease),
            attempt_id: claim.attempt_id.clone(),
            outcome: wire_outcome(DeliveryOutcome::Confirmed { status: 200 })
        }
    )
    .await
    .is_err());
    for stage in [Stage::BeforeConnect, Stage::BeforeTls, Stage::BeforeSubmit] {
        assert_eq!(
            worker(
                &f,
                wire::Command::Check {
                    lease: token(&lease),
                    attempt_id: claim.attempt_id.clone(),
                    claim_sha256: wire::claim_sha256(&claim).unwrap(),
                    stage
                }
            )
            .await
            .unwrap()["allowed"],
            true
        );
    }
    assert_eq!(
        worker(
            &f,
            wire::Command::Finish {
                lease: token(&lease),
                attempt_id: claim.attempt_id.clone(),
                outcome: wire_outcome(DeliveryOutcome::Confirmed { status: 200 })
            }
        )
        .await
        .unwrap()["state"],
        "confirmed"
    );
    assert!(worker(
        &f,
        wire::Command::Finish {
            lease: token(&lease),
            attempt_id: claim.attempt_id.clone(),
            outcome: wire_outcome(DeliveryOutcome::Confirmed { status: 200 })
        }
    )
    .await
    .is_err());
    assert!(worker(
        &f,
        wire::Command::Acquire {
            lease: token(&lease)
        }
    )
    .await
    .unwrap()["claim"]
        .is_null());
}

#[tokio::test]
async fn owner_disable_revoke_expiry_and_new_configuration_never_redeliver_lost_claim() {
    for mode in ["disable", "revoke", "expire", "change"] {
        let f = Fixture::new();
        f.request(f.configure(0, REQUEST, true)).await;
        f.incoming(mode);
        let lease = root(&f, wire::Command::Grant {}).await;
        worker(
            &f,
            wire::Command::Acquire {
                lease: token(&lease),
            },
        )
        .await
        .unwrap();
        match mode {
            "disable" => {
                f.request(f.configure(1, CHANGE, false)).await;
            }
            "change" => {
                f.request(f.configure(1, CHANGE, true)).await;
            }
            "revoke" => {
                root(&f, wire::Command::Revoke {}).await;
            }
            _ => {
                f.control
                    .0
                    .lock()
                    .unwrap()
                    .worker
                    .as_mut()
                    .unwrap()
                    .deadline = Instant::now() - Duration::from_secs(1);
            }
        }
        assert!(worker(
            &f,
            wire::Command::Acquire {
                lease: token(&lease)
            }
        )
        .await
        .is_err());
        assert_eq!(
            f.control
                .0
                .lock()
                .unwrap()
                .queue
                .as_ref()
                .unwrap()
                .status()
                .unwrap()
                .unknown,
            1
        );
        if mode != "disable" {
            let new = root(&f, wire::Command::Grant {}).await;
            assert!(worker(&f, wire::Command::Acquire { lease: token(&new) })
                .await
                .unwrap()["claim"]
                .is_null());
        }
    }
}

#[tokio::test]
async fn exact_owner_save_retry_preserves_live_lease_and_first_event_start() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    let lease = root(&f, wire::Command::Grant {}).await;
    f.incoming("arrived after root grant");
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["generation"],
        1
    );
    let v = worker(
        &f,
        wire::Command::Acquire {
            lease: token(&lease),
        },
    )
    .await
    .unwrap();
    assert!(v["claim"].is_object());
}

#[tokio::test]
async fn wrong_stage_sim_change_and_real_owner_revocation_retire_claim_without_success() {
    for mode in ["stage", "sim", "owner"] {
        let f = Fixture::new();
        f.request(f.configure(0, REQUEST, true)).await;
        f.incoming(mode);
        let lease = root(&f, wire::Command::Grant {}).await;
        let v = worker(
            &f,
            wire::Command::Acquire {
                lease: token(&lease),
            },
        )
        .await
        .unwrap();
        let claim: Claim = serde_json::from_value(v["claim"].clone()).unwrap();
        match mode {
            "sim" => {
                f.store
                    .handle()
                    .observe_line(rustsimhub_storage::LineObservation {
                        backend: "synthetic modem".into(),
                        fingerprint: Some([20; 32]),
                        status: rustsimhub_storage::LineStatus::Ready,
                    })
                    .unwrap();
            }
            "owner" => {
                let db = rusqlite::Connection::open(f.state.path().join("store.sqlite3")).unwrap();
                db.execute(
                    "UPDATE principals SET active=0,generation=generation+1 WHERE kind='owner'",
                    [],
                )
                .unwrap();
            }
            _ => {}
        }
        assert!(worker(
            &f,
            wire::Command::Check {
                lease: token(&lease),
                claim_sha256: wire::claim_sha256(&claim).unwrap(),
                attempt_id: claim.attempt_id,
                stage: if mode == "stage" {
                    Stage::BeforeSubmit
                } else {
                    Stage::BeforeConnect
                }
            }
        )
        .await
        .is_err());
        assert_eq!(
            f.control
                .0
                .lock()
                .unwrap()
                .queue
                .as_ref()
                .unwrap()
                .status()
                .unwrap()
                .unknown,
            1
        );
    }
}

#[tokio::test]
async fn lost_submit_permission_ack_is_unknown_even_if_worker_says_not_submitted() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    f.incoming("ambiguous permission ack");
    let lease = root(&f, wire::Command::Grant {}).await;
    let claim: Claim = serde_json::from_value(
        worker(
            &f,
            wire::Command::Acquire {
                lease: token(&lease),
            },
        )
        .await
        .unwrap()["claim"]
            .take(),
    )
    .unwrap();
    for stage in [Stage::BeforeConnect, Stage::BeforeTls, Stage::BeforeSubmit] {
        worker(
            &f,
            wire::Command::Check {
                lease: token(&lease),
                attempt_id: claim.attempt_id.clone(),
                claim_sha256: wire::claim_sha256(&claim).unwrap(),
                stage,
            },
        )
        .await
        .unwrap();
    }
    let v = worker(
        &f,
        wire::Command::Finish {
            lease: token(&lease),
            attempt_id: claim.attempt_id,
            outcome: wire_outcome(DeliveryOutcome::NotSubmitted {
                reason: Failure::Denied,
            }),
        },
    )
    .await
    .unwrap();
    assert_eq!(v["state"], "unknown");
}

#[tokio::test]
async fn restart_discards_ephemeral_grant_reopens_only_current_owner_and_preserves_unknown() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    f.incoming("restart inflight");
    let old = root(&f, wire::Command::Grant {}).await;
    worker(&f, wire::Command::Acquire { lease: token(&old) })
        .await
        .unwrap();
    f.control.0.lock().unwrap().worker = None;
    f.control.0.lock().unwrap().queue = None;
    let next = Controller::new(f.state.path(), f.store.handle());
    assert!(next
        .private_request(
            f.auth.clone(),
            Route::Worker,
            wire::Command::Acquire { lease: token(&old) }
        )
        .await
        .is_err());
    let state = next
        .private_request(f.auth.clone(), Route::Root, wire::Command::State {})
        .await
        .unwrap();
    assert_eq!(state["enabled"], true);
    assert_eq!(state["unknown"], 1);
    assert_eq!(state["lease_active"], false);
    let db = rusqlite::Connection::open(f.state.path().join("store.sqlite3")).unwrap();
    db.execute(
        "UPDATE principals SET generation=generation+1 WHERE kind='owner'",
        [],
    )
    .unwrap();
    next.0.lock().unwrap().queue = None;
    assert!(next
        .private_request(f.auth.clone(), Route::Root, wire::Command::Grant {})
        .await
        .is_err());
}

#[tokio::test]
async fn actual_socket_worker_client_uses_peer_uid_and_each_live_fence() {
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    f.incoming("socket payload");
    let lease = root(&f, wire::Command::Grant {}).await;
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let path = dir.path().join("core.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let auth = f.auth.clone();
    let c = f.control.clone();
    let access = Access {
        edge: 65529,
        worker: rustix::process::geteuid().as_raw(),
    };
    let (observed, busy_reply) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let mut observed = Some(observed);
        for connection in 0..7 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let role = access.route(&stream).unwrap();
            assert!(role == Route::Worker);
            handle(&mut stream, auth.clone(), c.clone(), role)
                .await
                .unwrap();
            if connection == 2 {
                observed.take().unwrap().send(()).unwrap();
            }
        }
    });
    assert!(wire::request(
        &path,
        rustix::process::geteuid().as_raw(),
        wire::Command::Grant {}
    )
    .await
    .is_err());
    let mut client = wire::Client::new(
        path.clone(),
        rustix::process::geteuid().as_raw(),
        token(&lease),
    );
    let claim = client.acquire().await.unwrap().unwrap();
    let (held, holding) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let auth = f.auth.clone();
    let holder = std::thread::spawn(move || {
        let _guard = auth.lock().unwrap();
        held.send(()).unwrap();
        released.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    holding.recv_timeout(Duration::from_secs(2)).unwrap();
    let (checked, ()) = tokio::join!(client.check(Stage::BeforeConnect, &claim), async {
        tokio::time::timeout(Duration::from_secs(2), busy_reply)
            .await
            .unwrap()
            .unwrap();
        release.send(()).unwrap();
        holder.join().unwrap();
    });
    checked.unwrap();
    for stage in [Stage::BeforeTls, Stage::BeforeSubmit] {
        client.check(stage, &claim).await.unwrap();
    }
    client
        .finish(
            &claim,
            DeliveryOutcome::Unknown {
                status: None,
                reason: Failure::Cancelled,
            },
        )
        .await
        .unwrap();
    server.await.unwrap();
    let state = f.control.0.lock().unwrap();
    let queue = state.queue.as_ref().unwrap();
    assert_eq!(queue.status().unwrap().unknown, 1);
    let receipts = queue.receipts(0, 1).unwrap();
    assert_eq!(receipts[0].state, State::Unknown);
    assert_eq!(receipts[0].failure_reason, Some(Failure::Cancelled));
}

#[tokio::test]
async fn actual_client_fence_hashes_the_payload_it_will_send_not_an_acquire_time_hint() {
    for field in ["url", "body", "bearer", "line", "generation"] {
        let f = Fixture::new();
        f.request(f.configure(0, REQUEST, true)).await;
        f.incoming(field);
        let lease = root(&f, wire::Command::Grant {}).await;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("core.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let auth = f.auth.clone();
        let c = f.control.clone();
        let access = Access {
            edge: 65529,
            worker: rustix::process::geteuid().as_raw(),
        };
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let route = access.route(&stream).unwrap();
                handle(&mut stream, auth.clone(), c.clone(), route)
                    .await
                    .unwrap();
            }
        });
        let mut client =
            wire::Client::new(path, rustix::process::geteuid().as_raw(), token(&lease));
        let mut claim = client.acquire().await.unwrap().unwrap();
        match field {
            "url" => {
                claim.https_request_mut().unwrap().url =
                    Secret::new("https://changed.invalid/other-target".into())
            }
            "body" => {
                claim.https_request_mut().unwrap().body = Secret::new("{\"modified\":true}".into())
            }
            "bearer" => {
                claim.https_request_mut().unwrap().bearer =
                    Some(Secret::new("modified-bearer".into()))
            }
            "line" => claim.line.0 += 1,
            _ => claim.generation += 1,
        }
        assert!(client.check(Stage::BeforeConnect, &claim).await.is_err());
        server.await.unwrap();
        assert_eq!(
            f.control
                .0
                .lock()
                .unwrap()
                .queue
                .as_ref()
                .unwrap()
                .status()
                .unwrap()
                .unknown,
            1
        );
    }
}

#[test]
fn routing_and_worker_protocol_reject_confused_roles_unbounded_frames_and_fields() {
    let a = Access {
        edge: 65529,
        worker: 65531,
    };
    assert!(a.uid(0) == Some(Route::Root));
    assert!(a.uid(65529) == Some(Route::Browser));
    assert!(a.uid(65531) == Some(Route::Worker));
    assert!(a.uid(65532).is_none());
    assert!(Access::new(65531, 65531).is_err());
    assert!(Access::new(0, 65531).is_err());
    for bytes in [vec![],vec![0;wire::MAX_FRAME+1],br#"{"protocol":4,"id":"11111111-1111-4111-8111-111111111111","command":{"op":"grant","owner":true}}"#.to_vec()] {
        assert!(wire::parse(&bytes).is_err());
    }
}

#[cfg(feature = "email-production-candidate")]
#[tokio::test]
async fn smtp_original_core_enforces_seven_stages_tagged_confirmation_and_ambiguity() {
    use rustsimhub_forwarder::smtp_candidate::{
        ConfirmationV1 as Confirm, DeliveryOutcomeV1 as Outcome,
    };
    for mode in [
        "confirmed",
        "http250",
        "early250",
        "acklost",
        "reordered",
        "duplicate",
        "revoked",
        "binding",
        "recipient",
    ] {
        let f = Fixture::new();
        let mut command = f.configure(0, REQUEST, true);
        if let AuthCommand::ForwardingConfigure { policy, .. } = &mut command {
            policy["targets"][0]["destination"] = json!({"kind":"email","smtp_host":"smtp.example.invalid","port":465,"tls":"implicit","username":"SYNTHETIC_USER","password":"SYNTHETIC_PASSWORD","mail_from":"sender@example.invalid","rcpt_to":"recipient@example.invalid"});
        } else {
            panic!("actual Owner configure");
        }
        assert_eq!(f.request(command).await["generation"], 1);
        f.incoming(mode);
        let lease = root(&f, wire::Command::Grant {}).await;
        let mut claim: Claim = serde_json::from_value(
            worker(
                &f,
                wire::Command::Acquire {
                    lease: token(&lease),
                },
            )
            .await
            .unwrap()["claim"]
                .take(),
        )
        .unwrap();
        assert!(claim.request.is_smtp());
        assert_eq!(claim.stages().len(), 7);
        let check = |claim: &Claim, stage| wire::Command::Check {
            lease: token(&lease),
            attempt_id: claim.attempt_id.clone(),
            claim_sha256: wire::claim_sha256(claim).unwrap(),
            stage,
        };
        if mode == "early250" {
            assert!(worker(
                &f,
                wire::Command::Finish {
                    lease: token(&lease),
                    attempt_id: claim.attempt_id.clone(),
                    outcome: Outcome::Confirmed {
                        confirmation: Confirm::Smtp { code: 250 }
                    }
                }
            )
            .await
            .is_err());
        } else if mode == "binding" || mode == "recipient" {
            let mut raw = serde_json::to_value(&claim).unwrap();
            if mode == "binding" {
                raw["binding"]["owner_generation"] = json!(2);
            } else {
                raw["request"]["request"]["config"]["to"] = json!("other@example.invalid");
            }
            claim = serde_json::from_value(raw).unwrap();
            assert!(worker(&f, check(&claim, Stage::BeforeConnect))
                .await
                .is_err());
        } else if mode == "reordered" {
            assert!(worker(&f, check(&claim, Stage::BeforeSmtpAuth))
                .await
                .is_err());
        } else {
            for stage in claim.stages() {
                worker(&f, check(&claim, *stage)).await.unwrap();
            }
            if mode == "duplicate" {
                assert!(worker(&f, check(&claim, Stage::BeforeSubmit))
                    .await
                    .is_err());
            } else if mode == "revoked" {
                root(&f, wire::Command::Revoke {}).await;
            } else {
                let outcome = match mode {
                    "acklost" => Outcome::NotSubmitted {
                        reason: Failure::Denied,
                    },
                    "http250" => Outcome::Confirmed {
                        confirmation: Confirm::Http { status: 250 },
                    },
                    _ => Outcome::Confirmed {
                        confirmation: Confirm::Smtp { code: 250 },
                    },
                };
                let result = worker(
                    &f,
                    wire::Command::Finish {
                        lease: token(&lease),
                        attempt_id: claim.attempt_id.clone(),
                        outcome,
                    },
                )
                .await;
                if mode == "http250" {
                    assert!(result.is_err());
                } else {
                    assert_eq!(
                        result.unwrap()["state"],
                        if mode == "confirmed" {
                            "confirmed"
                        } else {
                            "unknown"
                        }
                    );
                }
            }
        }
        root(&f, wire::Command::Revoke {}).await;
        let status = root(&f, wire::Command::State {}).await;
        assert_eq!(status["unknown"], if mode == "confirmed" { 0 } else { 1 });
        let new = root(&f, wire::Command::Grant {}).await;
        assert!(worker(&f, wire::Command::Acquire { lease: token(&new) })
            .await
            .unwrap()["claim"]
            .is_null());
    }
}

fn set_line(f: &Fixture, status: rustsimhub_storage::LineStatus, fingerprint: Option<[u8; 32]>) {
    f.store
        .handle()
        .observe_line(rustsimhub_storage::LineObservation {
            backend: "synthetic modem".into(),
            fingerprint,
            status,
        })
        .unwrap();
}

#[tokio::test]
async fn transient_line_waits_without_renewal_or_reserving_a_message() {
    use rustsimhub_storage::LineStatus::*;
    let f = Fixture::new();
    f.request(f.configure(0, REQUEST, true)).await;
    let lease = root(&f, wire::Command::Grant {}).await;
    let poll = || wire::Command::Acquire {
        lease: token(&lease),
    };
    let deadline = || {
        f.control
            .0
            .lock()
            .unwrap()
            .worker
            .as_ref()
            .unwrap()
            .deadline
    };
    let original = deadline();
    f.incoming("pending");
    set_line(&f, Observing, Some([19; 32]));
    for _ in 0..2 {
        assert_eq!(
            worker(&f, poll()).await.unwrap(),
            json!({"claim":null,"claim_sha256":null})
        );
        assert_eq!(deadline(), original);
    }
    set_line(&f, Ready, Some([19; 32]));
    assert!(worker(&f, poll()).await.unwrap()["claim"].is_object());
    set_line(&f, Unavailable, None);
    assert!(matches!(worker(&f, poll()).await, Err(Error::Forbidden)));
}

#[tokio::test]
async fn transient_line_cannot_bypass_revocation_expiry_or_sim_change() {
    use rustsimhub_storage::LineStatus::*;
    for mode in ["revoke", "expire", "disable", "change", "absent", "locked"] {
        let f = Fixture::new();
        f.request(f.configure(0, REQUEST, true)).await;
        let lease = root(&f, wire::Command::Grant {}).await;
        let poll = || wire::Command::Acquire {
            lease: token(&lease),
        };
        f.incoming("previous line");
        set_line(&f, Unavailable, None);
        assert!(worker(&f, poll()).await.unwrap()["claim"].is_null());
        match mode {
            "revoke" => {
                root(&f, wire::Command::Revoke {}).await;
            }
            "expire" => {
                f.control
                    .0
                    .lock()
                    .unwrap()
                    .worker
                    .as_mut()
                    .unwrap()
                    .deadline = Instant::now() - Duration::from_secs(1)
            }
            "disable" => {
                f.request(f.configure(1, CHANGE, false)).await;
            }
            "change" => {
                set_line(&f, Ready, Some([20; 32]));
                assert!(worker(&f, poll()).await.unwrap()["claim"].is_null());
                continue;
            }
            "absent" => set_line(&f, Absent, None),
            _ => set_line(&f, Locked, None),
        }
        assert!(matches!(worker(&f, poll()).await, Err(Error::Forbidden)));
    }
}
