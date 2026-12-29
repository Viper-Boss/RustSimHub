// SPDX-License-Identifier: AGPL-3.0-only
//! Real signed Owner, temporary Store/outbox, synthetic SIMs and loopback TLS.
use super::*;
use rustsimhub_domain::LineEpoch;
use rustsimhub_storage::{Handle, IncomingSms, LineObservation, LineStatus, SmsSummary};
use uuid::Uuid;

const TARGET: &str = "00000000-0000-4000-8000-000000000002";
const RULE: &str = "00000000-0000-4000-8000-000000000003";

fn id() -> String {
    Uuid::new_v4().to_string()
}

fn observe(h: &Handle, card: u8) -> LineEpoch {
    h.observe_line(LineObservation {
        backend: "synthetic".into(),
        fingerprint: Some([card; 32]),
        status: LineStatus::Ready,
    })
    .unwrap()
    .line
}

fn receive(h: &Handle, line: LineEpoch, source: &str, stamp: &str) -> SmsSummary {
    h.receive_sms(IncomingSms {
        line,
        source: source.into(),
        sender: "synthetic".into(),
        timestamp: stamp.into(),
        text: "same synthetic content".into(),
        data: vec![],
    })
    .unwrap()
}

fn policy(url: &str, bearer: &str) -> Policy {
    Policy {
        enabled: true,
        targets: vec![Target {
            id: TARGET.into(),
            destination: Destination::Webhook {
                url: Secret::new(url.into()),
                bearer: Some(Secret::new(bearer.into())),
            },
        }],
        rules: vec![Rule {
            id: RULE.into(),
            targets: vec![TARGET.into()],
            sender_equals: None,
            body_contains: None,
            line: None,
            share: Share::Notice,
            conditions: None,
        }],
    }
}

fn configured(s: &mut SignedStore, url: &str) -> (Handle, LineEpoch, Binding, Queue) {
    let h = s.store.handle();
    let line = observe(&h, 1);
    let binding = Binding::from_owner(&mut s.auth, s.token.expose()).unwrap();
    let mut q = Queue::open(s.directories[2].path(), binding.clone()).unwrap();
    q.configure_owner(
        &mut s.auth,
        &h,
        s.token.expose(),
        0,
        &id(),
        policy(url, "old-synthetic-token"),
    )
    .unwrap();
    (h, line, binding, q)
}

#[test]
fn purge_before_delayed_capture_does_not_promote_a_duplicate_or_hide_a_distinct_sms() {
    for stamp in ["timestamp-a", ""] {
        let mut s = signed_store();
        let (h, line, binding, mut q) = configured(&mut s, "https://example.invalid/synthetic");
        let original = receive(&h, line, "primary", stamp);
        assert_eq!(q.capture_current(&s.auth, &h, 1).unwrap(), 1);
        let claim = q.claim_current(&s.auth, &h, 1).unwrap().unwrap();
        q.finish(&binding, &claim, State::Confirmed).unwrap();

        let mirror = receive(&h, line, "mirror", stamp);
        assert_ne!(mirror.id, original.id);
        assert_eq!(mirror.duplicate_candidate.as_ref(), Some(&original.id));
        let owner = s.auth.current_principal(binding.owner_key).unwrap();
        h.set_sms_deleted(owner.clone(), original.id.clone(), true)
            .unwrap();
        let status = h.sms_folder_status(owner.clone()).unwrap();
        assert_eq!(
            h.apply_sms_folder(owner, status.version, status.head_seq, true)
                .unwrap(),
            1
        );
        assert!(matches!(
            h.sms_detail(original.id.clone()),
            Err(rustsimhub_storage::Error::NotFound)
        ));
        assert!(h
            .sms_detail(mirror.id.clone())
            .unwrap()
            .summary
            .duplicate_candidate
            .is_none());
        drop(q);
        let mut q = Queue::open_current(s.directories[2].path(), &s.auth).unwrap();
        assert_eq!(q.capture_current(&s.auth, &h, 1).unwrap(), 0);
        assert!(q.claim_current(&s.auth, &h, 1).unwrap().is_none());
        let fresh = receive(&h, line, "distinct", "timestamp-b");
        let history = q
            .prepare_history_owner(
                &mut s.auth,
                &h,
                s.token.expose(),
                1,
                &id(),
                crate::HistoryRange {
                    after: None,
                    limit: 16,
                    targets: vec![TARGET.into()],
                },
            )
            .unwrap();
        assert_eq!(history.preview.deliveries.len(), 1);
        assert_eq!(history.preview.deliveries[0].message_id, fresh.id);
        assert_eq!(q.capture_current(&s.auth, &h, 1).unwrap(), 1);
        assert_eq!(receive(&h, line, "distinct", "timestamp-b").id, fresh.id);
        assert_eq!(q.capture_current(&s.auth, &h, 1).unwrap(), 0);
        let next = observe(&h, 2);
        let other = receive(&h, next, "mirror", stamp);
        assert_ne!(other.id, mirror.id);
        assert_eq!(q.capture_current(&s.auth, &h, 1).unwrap(), 1);
        let current = q.claim_current(&s.auth, &h, 1).unwrap().unwrap();
        assert_eq!(current.line, next);
        let rows = q.receipts(0, 16).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].state, State::Confirmed);
        assert_eq!(rows[1].message_id, fresh.id);
        assert_eq!(rows[1].state, State::Cancelled);
        assert_eq!(rows[2].message_id, other.id);
        assert_eq!(rows[2].id, current.id);
    }
}

struct Live<F>(F);
impl<F: FnMut(Stage, &Claim) -> Result<()>> Fence for Live<F> {
    async fn check(&mut self, stage: Stage, claim: &Claim) -> Result<()> {
        (self.0)(stage, claim)
    }
}

#[derive(Clone, Copy)]
enum Change {
    Disable,
    Rotate,
    Revoke,
    ReplaceSim,
}

#[tokio::test]
async fn durable_changes_around_connect_tls_and_submit_fence_the_old_attempt() {
    for change in [
        Change::Disable,
        Change::Rotate,
        Change::Revoke,
        Change::ReplaceSim,
    ] {
        for boundary in [Stage::BeforeConnect, Stage::BeforeTls, Stage::BeforeSubmit] {
            let mut server = Server::start(response("200 OK", b"{}")).await;
            let mut s = signed_store();
            let (h, line, binding, mut q) = configured(&mut s, &server.url());
            receive(&h, line, "first", "one");
            receive(&h, line, "second", "two");
            assert_eq!(q.capture_current(&s.auth, &h, 1).unwrap(), 2);
            let claim = q.claim_current(&s.auth, &h, 1).unwrap().unwrap();
            let sender = HttpsSender::new(vec![server.certificate.clone()]).unwrap();
            let mut egress = route(&server);
            let (_stop, cancel) = watch::channel(false);
            let mut changed = false;
            let mut gate = Live(|stage, c: &Claim| {
                if stage == boundary {
                    q.check_current_claim(&s.auth, &h, c)?;
                    changed = true;
                    match change {
                        Change::Disable => {
                            q.set_enabled_owner(
                                &mut s.auth,
                                &h,
                                s.token.expose(),
                                1,
                                &id(),
                                false,
                            )?;
                        }
                        Change::Rotate => {
                            q.configure_owner(
                                &mut s.auth,
                                &h,
                                s.token.expose(),
                                1,
                                &id(),
                                policy(&server.url(), "new-synthetic-token"),
                            )?;
                        }
                        Change::Revoke => {
                            let db = rusqlite::Connection::open(
                                s.directories[0].path().join("store.sqlite3"),
                            )?;
                            assert_eq!(db.execute("UPDATE principals SET active=0,generation=generation+1 WHERE kind='owner'", [])?, 1);
                        }
                        Change::ReplaceSim => {
                            assert_ne!(observe(&h, 2), line);
                        }
                    }
                }
                q.check_current_claim(&s.auth, &h, c)
            });
            let outcome = sender.deliver(&claim, &mut egress, &mut gate, cancel).await;
            assert!(changed);
            assert_eq!(
                outcome,
                DeliveryOutcome::NotSubmitted {
                    reason: Failure::Denied
                }
            );
            assert_eq!(egress.calls, usize::from(boundary != Stage::BeforeConnect));
            if egress.calls != 0 {
                server.joined().await;
            }
            assert!(server.seen.lock().unwrap().is_empty());
            assert!(q.check_current_claim(&s.auth, &h, &claim).is_err());
            match change {
                Change::Revoke | Change::ReplaceSim => {
                    q.finish(&binding, &claim, State::Unknown).unwrap();
                    if matches!(change, Change::Revoke) {
                        assert!(q.claim_current(&s.auth, &h, 1).is_err());
                        drop(q);
                        assert!(Queue::open_current(s.directories[2].path(), &s.auth).is_err());
                        continue;
                    }
                    assert!(q.claim_current(&s.auth, &h, 1).unwrap().is_none());
                }
                Change::Disable | Change::Rotate => {
                    assert!(q.claim_current(&s.auth, &h, 1).is_err());
                    assert!(q.finish(&binding, &claim, State::Confirmed).is_err());
                }
            }
            let receipts = q.receipts(0, 16).unwrap();
            assert_eq!(receipts[0].state, State::Unknown);
            assert_eq!(receipts[1].state, State::Cancelled);
            if matches!(change, Change::Rotate) {
                receive(&h, line, "third", "three");
                assert_eq!(q.capture_current(&s.auth, &h, 2).unwrap(), 1);
                let next = q.claim_current(&s.auth, &h, 2).unwrap().unwrap();
                assert!(
                    next.https_request()
                        .unwrap()
                        .bearer
                        .as_ref()
                        .unwrap()
                        .expose()
                        == "new-synthetic-token"
                );
                assert_ne!(next.attempt_id, claim.attempt_id);
            }
            let views = serde_json::to_string(&(
                q.log_page(Default::default(), None, 16).unwrap(),
                q.policy_view().unwrap(),
                q.status().unwrap(),
            ))
            .unwrap();
            assert!(!views.contains("synthetic-token"));
        }
    }
}

#[tokio::test]
async fn disable_after_http_body_before_late_204_fences_ack_through_restart_and_reenable() {
    use std::cell::RefCell;
    let release = Arc::new(Notify::new());
    let mut server = Server::start(Reply::LateAck(release.clone())).await;
    let mut s = signed_store();
    let (h, line, binding, mut q) = configured(&mut s, &server.url());
    receive(&h, line, "sent", "one");
    receive(&h, line, "unsent", "two");
    assert_eq!(q.capture_current(&s.auth, &h, 1).unwrap(), 2);
    let claim = q.claim_current(&s.auth, &h, 1).unwrap().unwrap();
    let state = RefCell::new((&mut s.auth, &mut q));
    let mut gate = Live(|_, c: &Claim| {
        let state = state.borrow();
        state.1.check_current_claim(state.0, &h, c)
    });
    let sender = HttpsSender::new(vec![server.certificate.clone()]).unwrap();
    let mut egress = route(&server);
    let (_stop, cancel) = watch::channel(false);
    let disable = async {
        timeout(Duration::from_secs(3), server.received.notified())
            .await
            .unwrap();
        let (auth, queue) = &mut *state.borrow_mut();
        queue
            .set_enabled_owner(auth, &h, s.token.expose(), 1, &id(), false)
            .unwrap();
        receive(&h, line, "off", "three");
        release.notify_one();
    };
    let (outcome, ()) = tokio::join!(
        sender.deliver(&claim, &mut egress, &mut gate, cancel),
        disable
    );
    assert_eq!(outcome, DeliveryOutcome::Confirmed { status: 204 });
    assert!(matches!(
        q.finish(&binding, &claim, outcome.queue_state()),
        Err(Error::Stale)
    ));
    server.joined().await;
    assert_eq!(server.seen.lock().unwrap().len(), 1);
    drop(q);
    let mut q = Queue::open_current(s.directories[2].path(), &s.auth).unwrap();
    q.set_enabled_owner(&mut s.auth, &h, s.token.expose(), 2, &id(), true)
        .unwrap();
    assert_eq!(q.capture_current(&s.auth, &h, 3).unwrap(), 0);
    assert!(q.claim_current(&s.auth, &h, 3).unwrap().is_none());
    let rows = q.receipts(0, 16).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].state, State::Unknown);
    assert_eq!(rows[1].state, State::Cancelled);
}
