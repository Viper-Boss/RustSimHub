// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use std::os::unix::fs::PermissionsExt;
use tempfile::TempDir;

const REALM: &str = "00000000-0000-4000-8000-000000000001";
const TARGET: &str = "00000000-0000-4000-8000-000000000002";
const RULE: &str = "00000000-0000-4000-8000-000000000003";
fn binding() -> Binding {
    Binding {
        device_key: [1; 32],
        realm: REALM.into(),
        owner_key: [2; 32],
        owner_generation: 1,
    }
}
fn id() -> String {
    Uuid::new_v4().to_string()
}
fn head(seq: u64) -> InboxCursor {
    InboxCursor {
        db_epoch: REALM.into(),
        seq: seq.to_string(),
    }
}
fn policy() -> Policy {
    Policy {
        enabled: true,
        targets: vec![Target {
            id: TARGET.into(),
            destination: Destination::Webhook {
                url: Secret::new("https://example.invalid/synthetic".into()),
                bearer: Some(Secret::new("synthetic-bearer".into())),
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
fn message() -> Message {
    Message {
        id: id(),
        line: LineEpoch(2),
        sender: "synthetic sender".into(),
        timestamp: "synthetic time".into(),
        body: "合成验证码 123456 🙂".into(),
        duplicate_candidate: false,
        binary: false,
    }
}
fn directory() -> TempDir {
    let d = TempDir::new().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
    d
}

#[test]
fn closed_writer_releases_even_a_duplicated_description_without_unlocking_its_successor() {
    let directory = directory();
    let first = Queue::open(directory.path(), binding()).unwrap();
    // dup and a fork-inherited FD share the flock open-file description. The
    // queue's lifetime must end ownership even if such a description survives.
    let inherited = first._lock.0.try_clone().unwrap();
    assert!(matches!(
        Queue::open(directory.path(), binding()),
        Err(Error::Busy)
    ));
    drop(first);
    let successor = Queue::open(directory.path(), binding())
        .expect("a closed queue must not leave writer ownership in an inherited FD");
    assert!(!successor.status().unwrap().enabled);
    drop(inherited);
    assert!(matches!(
        Queue::open(directory.path(), binding()),
        Err(Error::Busy)
    ));
    drop(successor);
    assert!(Queue::open(directory.path(), binding()).is_ok());
}
fn queue() -> (TempDir, Queue) {
    let d = directory();
    let q = Queue::open(d.path(), binding()).unwrap();
    (d, q)
}
fn enabled() -> (TempDir, Queue) {
    let (d, mut q) = queue();
    q.configure(&binding(), 0, &id(), policy(), head(5))
        .unwrap();
    (d, q)
}

#[test]
fn extended_rules_persist_filter_and_enqueue_only_sanitized_immutable_payloads() {
    let (d, mut q) = queue();
    let mut p = policy();
    p.rules[0].share = Share::MaskedText;
    p.rules[0].conditions = Some(RuleConditions {
        body_regex: Some(BodyPattern::new("验证码 [0-9]{6}".into()).unwrap()),
        time_window: Some(TimeWindow {
            start_minute: 540,
            end_minute: 600,
            utc_offset_minutes: 480,
        }),
    });
    q.configure(&binding(), 0, &id(), p, head(5)).unwrap();
    let mut m = message();
    m.timestamp = "2026-10-27T11:00:00+08:00".into();
    assert_eq!(q.ingest(&binding(), 1, head(6), Some(&m)).unwrap(), 0);
    assert_eq!(q.event_cursor().unwrap().seq, "6");
    m.id = id();
    m.timestamp = "2026-10-27T09:30:00+08:00".into();
    assert_eq!(q.ingest(&binding(), 1, head(7), Some(&m)).unwrap(), 1);
    // Opening the same real DB again preserves both filter semantics and the outbox.
    drop(q);
    let mut q = Queue::open(d.path(), binding()).unwrap();
    assert_eq!(q.policy_view().unwrap().rules[0].share, Share::MaskedText);
    let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    let body = crate::model::test_https(&claim.request).body.expose();
    assert!(body.contains("******"));
    assert!(!body.contains("123456"));
    assert!(!body.contains("synthetic sender"));
    assert_eq!(q.ingest(&binding(), 1, head(7), Some(&m)).unwrap(), 0);
    assert_eq!(q.sms_delivery(&m.id).unwrap(), (false, true));
    assert_eq!(
        q.sms_delivery_totals(&m.id, 2).unwrap().unwrap().in_flight,
        1
    );
    assert_eq!(q.sms_delivery_totals(&m.id, 3).unwrap(), None);
    q.conn.execute("INSERT INTO receipt_timing(seq,requeued_at) SELECT seq,unixepoch() FROM jobs WHERE id=?", [&claim.id]).unwrap();
    q.finish(&binding(), &claim, State::Confirmed).unwrap();
    let summary = q.sms_delivery_totals(&m.id, 2).unwrap().unwrap();
    assert_eq!(summary.confirmed, 1);
    assert!(summary.last_confirmed.is_some());
    assert!(summary.first_queued.is_some() && summary.last_requeued.is_some());
    assert_eq!(summary.channel, Some("webhook"));
    assert_eq!(summary.rule, Some(1));
    let text = serde_json::to_string(&summary).unwrap();
    for hidden in [
        m.id.as_str(),
        TARGET,
        RULE,
        "123456",
        "synthetic sender",
        "synthetic-bearer",
        "example.invalid",
    ] {
        assert!(!text.contains(hidden));
    }
    assert_eq!(q.sms_delivery(&m.id).unwrap(), (true, false));
    assert_eq!(q.confirmed_sms_id(&claim).unwrap().as_ref(), Some(&m.id));
    q.conn
        .execute(
            "INSERT INTO receipt_call(seq,kind) SELECT seq,'missed_call' FROM jobs WHERE id=?",
            [&claim.id],
        )
        .unwrap();
    assert_eq!(q.sms_delivery(&m.id).unwrap(), (false, false));
    assert_eq!(q.sms_delivery_totals(&m.id, 2).unwrap(), None);
    assert!(q.confirmed_sms_id(&claim).unwrap().is_none());
    assert_eq!(
        q.prune_terminal(&binding(), 1, i64::MAX, |_| panic!("call is not an SMS"))
            .unwrap(),
        1
    );
}

#[test]
fn paired_sms_trace_respects_hidden_receipts_and_does_not_relabel_history() {
    let (_d, mut q) = enabled();
    let m = message();
    assert_eq!(q.ingest(&binding(), 1, head(6), Some(&m)).unwrap(), 1);
    let c = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    q.finish(&binding(), &c, State::Confirmed).unwrap();
    q.configure(&binding(), 1, &id(), Policy::default(), head(6))
        .unwrap();
    let summary = q.sms_delivery_totals(&m.id, 2).unwrap().unwrap();
    assert_eq!(summary.confirmed, 1);
    assert!(summary.channel.is_none() && summary.rule.is_none());
    q.conn
        .execute("UPDATE receipt_display SET hidden=1", [])
        .unwrap();
    assert_eq!(q.sms_delivery_totals(&m.id, 2).unwrap(), None);
}

#[test]
fn pruning_requires_durable_reads_after_owner_and_generation_checks() {
    let (dir, mut q) = enabled();
    let first = message();
    let second = message();
    for (seq, sms) in [(6, &first), (7, &second)] {
        q.ingest(&binding(), 1, head(seq), Some(sms)).unwrap();
        let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
        q.finish(&binding(), &claim, State::Confirmed).unwrap();
    }
    let through = q.receipts(0, 1).unwrap()[0].seq.parse().unwrap();
    let mut other = binding();
    other.owner_generation += 1;
    let unexpected = |_: &[String]| panic!("unauthorized read mark");
    assert!(matches!(
        q.prune_terminal(&other, 1, through, unexpected),
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        q.prune_terminal(&binding(), 0, through, unexpected),
        Err(Error::Stale)
    ));
    assert!(matches!(
        q.prune_terminal(&binding(), 1, -1, unexpected),
        Err(Error::Invalid)
    ));
    assert_eq!(q.prune_terminal(&binding(), 1, 0, unexpected).unwrap(), 0);
    assert!(matches!(
        q.prune_terminal(&binding(), 1, through, |ids| {
            assert_eq!(ids, std::slice::from_ref(&first.id));
            Err(Error::Busy)
        }),
        Err(Error::Busy)
    ));
    drop(q);
    let mut q = Queue::open(dir.path(), binding()).unwrap();
    assert!(q.claim(&binding(), 1, LineEpoch(2)).unwrap().is_none());
    assert_eq!(q.sms_delivery(&first.id).unwrap(), (true, false));
    assert_eq!(q.sms_delivery(&second.id).unwrap(), (true, false));
    // A crash or SQL failure after the ledger write must also be retryable.
    q.conn
        .execute_batch(
            "CREATE TRIGGER abort_prune BEFORE DELETE ON jobs
                           BEGIN SELECT RAISE(ABORT,'synthetic'); END;",
        )
        .unwrap();
    let mut durable = std::collections::BTreeSet::new();
    assert!(q
        .prune_terminal(&binding(), 1, through, |ids| {
            durable.extend(ids.iter().cloned());
            Ok(())
        })
        .is_err());
    assert!(durable.contains(&first.id));
    assert_eq!(q.sms_delivery(&first.id).unwrap(), (true, false));
    q.conn.execute_batch("DROP TRIGGER abort_prune").unwrap();
    let mut saved = vec![];
    assert_eq!(
        q.prune_terminal(&binding(), 1, through, |ids| {
            saved.extend_from_slice(ids);
            Ok(())
        })
        .unwrap(),
        1
    );
    assert_eq!(saved, std::slice::from_ref(&first.id));
    assert_eq!(q.sms_delivery(&first.id).unwrap(), (false, false));
    assert_eq!(q.sms_delivery(&second.id).unwrap(), (true, false));
    assert_eq!(
        q.prune_terminal(&binding(), 1, through, unexpected)
            .unwrap(),
        0
    );
}

#[test]
fn delivery_timing_survives_restart_and_ignores_missing_or_future_clocks() {
    let (d, mut q) = enabled();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    q.conn
        .execute_batch("DROP TABLE receipt_timing; UPDATE receipt_display SET recorded_at=NULL")
        .unwrap();
    drop(q);
    let mut q = Queue::open(d.path(), binding()).unwrap();
    assert_eq!(q.status().unwrap().oldest_pending_seconds, None);
    q.conn
        .execute_batch("UPDATE receipt_display SET recorded_at=unixepoch()+3600")
        .unwrap();
    assert_eq!(q.status().unwrap().oldest_pending_seconds, None);
    q.conn
        .execute_batch("UPDATE receipt_display SET recorded_at=unixepoch()-600")
        .unwrap();
    let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    assert!(q.status().unwrap().oldest_pending_seconds.unwrap() >= 600);
    assert_eq!(q.status().unwrap().last_confirmed_at, None);
    q.finish(&binding(), &claim, State::Confirmed).unwrap();
    let status = q.status().unwrap();
    assert_eq!(status.oldest_pending_seconds, None);
    let at = status.last_confirmed_at.unwrap();
    q.conn
        .execute_batch("UPDATE receipt_display SET recorded_at=unixepoch()")
        .unwrap();
    assert_eq!(q.status().unwrap().sms_today["confirmed"], 1);
    drop(q);
    let q = Queue::open(d.path(), binding()).unwrap();
    assert_eq!(q.status().unwrap().last_confirmed_at, Some(at));
}

#[test]
fn receipt_failure_is_atomic_optional_and_follows_retention() {
    let (d, q) = enabled();
    // An older schema has no diagnostic table. The first open must preserve its state.
    q.conn.execute_batch("DROP TABLE receipt_failure").unwrap();
    drop(q);
    let mut q = Queue::open(d.path(), binding()).unwrap();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    let record = q.receipts(0, 1).unwrap().remove(0);
    assert_eq!(record.state, State::InFlight);
    assert!(serde_json::to_value(record)
        .unwrap()
        .get("failure_reason")
        .is_none());
    q.conn
        .execute_batch(
            "CREATE TRIGGER reject_failure BEFORE INSERT ON receipt_failure
         BEGIN SELECT RAISE(ABORT,'synthetic'); END;",
        )
        .unwrap();
    assert!(q
        .finish_report(&binding(), &claim, State::Failed, Some(crate::Failure::Tls))
        .is_err());
    assert_eq!(q.receipts(0, 1).unwrap()[0].state, State::InFlight);
    q.conn.execute_batch("DROP TRIGGER reject_failure").unwrap();
    q.finish_report(&binding(), &claim, State::Failed, Some(crate::Failure::Tls))
        .unwrap();
    assert!(matches!(
        q.finish_report(
            &binding(),
            &claim,
            State::Unknown,
            Some(crate::Failure::Deadline)
        ),
        Err(Error::Stale)
    ));
    drop(q);
    let mut q = Queue::open(d.path(), binding()).unwrap();
    assert_eq!(
        q.receipts(0, 1).unwrap()[0].failure_reason,
        Some(crate::Failure::Tls)
    );
    let page = q.log_page(LogFilter::default(), None, 1).unwrap();
    let record = serde_json::to_value(&page.records[0]).unwrap();
    assert_eq!(record["failure_reason"], "tls");
    assert_eq!(record["state"], "failed");
    q.conn
        .execute(
            "UPDATE receipt_failure SET reason='synthetic_private_value'",
            [],
        )
        .unwrap();
    assert!(q.receipts(0, 1).unwrap()[0].failure_reason.is_none());
    assert_eq!(
        q.prune_terminal(&binding(), 1, i64::MAX, |_| panic!("no confirmed SMS"))
            .unwrap(),
        1
    );
    let count: i64 = q
        .conn
        .query_row("SELECT count(*) FROM receipt_failure", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn failed_extended_edit_keeps_policy_cursor_and_receipts_unchanged() {
    let (_d, mut q) = enabled();
    let before = serde_json::to_value(q.policy_view().unwrap()).unwrap();
    let mut v = before.clone();
    v["rules"][0]["share"] = "masked_text".into();
    v["targets"][0] = serde_json::json!({"id":TARGET,"destination":{"kind":"keep"}});
    let edit: PolicyEdit = serde_json::from_value(v.clone()).unwrap();
    assert!(q.resolve_policy_edit(&binding(), edit).is_err());
    assert_eq!(
        serde_json::to_value(q.policy_view().unwrap()).unwrap(),
        before
    );
    assert_eq!(q.event_cursor().unwrap().seq, "5");
    v["rules_revision"] = 2.into();
    let edit: PolicyEdit = serde_json::from_value(v).unwrap();
    let p = q.resolve_policy_edit(&binding(), edit).unwrap();
    q.configure(&binding(), 1, &id(), p, head(5)).unwrap();
    let legacy = serde_json::json!({"enabled":true,"targets":[{"id":TARGET,"destination":{"kind":"keep"}}],"rules":[{"id":RULE,"targets":[TARGET],"share":"notice"}]});
    assert!(q
        .resolve_policy_edit(&binding(), serde_json::from_value(legacy).unwrap())
        .is_err());
    assert_eq!(q.status().unwrap().generation, 2);
    assert_eq!(q.status().unwrap().queued, 0);
}

#[test]
fn cached_policy_is_reused_but_never_hides_changed_or_corrupt_database_bytes() {
    let (_d, mut q) = enabled();
    let first = q.meta().unwrap().policy;
    let second = q.meta().unwrap().policy;
    assert!(std::sync::Arc::ptr_eq(&first, &second));
    let mut p = policy();
    p.rules[0].share = Share::MaskedText;
    q.configure(&binding(), 1, &id(), p, head(5)).unwrap();
    let changed = q.meta().unwrap().policy;
    assert!(!std::sync::Arc::ptr_eq(&first, &changed));
    assert_eq!(changed.rules[0].share, Share::MaskedText);
    // No generation change: even corruption outside the normal writer cannot
    // make a successful cache hit return stale policy or old compiled filters.
    q.conn
        .execute(
            "UPDATE meta SET policy=?",
            ["{\"enabled\":true,\"invalid\":true}"],
        )
        .unwrap();
    assert!(q.status().is_err());
    assert!(q.ingest(&binding(), 2, head(6), Some(&message())).is_err());
}

#[test]
fn recent_receipts_use_an_exclusive_descending_cursor_without_changing_legacy_order() {
    let (_dir, mut queue) = enabled();
    for _ in 0..3 {
        queue
            .enqueue_test(&binding(), 1, &id(), TARGET, LineEpoch(2))
            .unwrap();
    }
    let sequences = |rows: Vec<Receipt>| rows.into_iter().map(|row| row.seq).collect::<Vec<_>>();
    assert_eq!(
        sequences(queue.recent_receipts(None, 2).unwrap()),
        ["3", "2"]
    );
    assert_eq!(sequences(queue.recent_receipts(Some(2), 2).unwrap()), ["1"]);
    assert!(queue.recent_receipts(Some(1), 2).unwrap().is_empty());
    assert!(queue.recent_receipts(Some(0), 2).is_err());
    assert!(queue.recent_receipts(None, 33).is_err());
    assert_eq!(sequences(queue.receipts(0, 3).unwrap()), ["1", "2", "3"]);
}

fn probe() -> (TempDir, Queue, String) {
    let (d, mut q) = queue();
    let mut p = policy();
    p.enabled = false;
    q.configure(&binding(), 0, &id(), p, head(5)).unwrap();
    let request = id();
    q.begin_probe(&binding(), 1, &request, TARGET).unwrap();
    (d, q, request)
}

#[test]
fn probe_never_enables_saved_policy_or_ingests_real_sms() {
    let (_d, mut q, request) = probe();
    assert!(q.status().unwrap().enabled);
    assert_eq!(
        q.ingest(&binding(), 1, head(6), Some(&message())).unwrap(),
        0
    );
    assert_eq!(q.event_cursor().unwrap().seq, "5");
    let (enabled, encoded): (bool, String) = q
        .conn
        .query_row("SELECT enabled,policy FROM meta", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert!(!enabled);
    assert!(!serde_json::from_str::<Policy>(&encoded).unwrap().enabled);
    let receipt = q
        .enqueue_test(&binding(), 1, &request, TARGET, LineEpoch(2))
        .unwrap();
    assert!(receipt.synthetic);
    assert!(q
        .enqueue_test(&binding(), 1, &id(), TARGET, LineEpoch(2))
        .is_err());
    assert!(q
        .configure(&binding(), 1, &id(), policy(), head(6))
        .is_err());
    assert!(q.end_probe(&request).unwrap());
    assert!(!q.status().unwrap().enabled);
    assert_eq!(
        q.test_receipt(&binding(), &request).unwrap().unwrap().state,
        State::Cancelled
    );
}

#[test]
fn probe_cleanup_is_exact_and_preserves_unknown_after_submit() {
    let (_d, mut q, request) = probe();
    q.enqueue_test(&binding(), 1, &request, TARGET, LineEpoch(2))
        .unwrap();
    let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    assert!(!q.end_probe(&id()).unwrap());
    assert!(q.probe_active());
    assert!(q.end_probe(&request).unwrap());
    assert_eq!(
        q.test_receipt(&binding(), &request).unwrap().unwrap().state,
        State::Unknown
    );
    assert!(q.finish(&binding(), &claim, State::Confirmed).is_err());
    assert!(q.begin_probe(&binding(), 1, &request, TARGET).is_err());
    assert!(q.begin_probe(&binding(), 1, &id(), TARGET).is_err());
}

#[test]
fn probe_has_a_fixed_deadline_and_no_renewal() {
    let (_d, mut q, request) = probe();
    q.enqueue_test(&binding(), 1, &request, TARGET, LineEpoch(2))
        .unwrap();
    q.probe.as_mut().unwrap().deadline = Instant::now() - Duration::from_millis(1);
    assert!(!q.status().unwrap().enabled);
    assert!(q.claim(&binding(), 1, LineEpoch(2)).is_err());
    assert!(q.begin_probe(&binding(), 1, &id(), TARGET).is_err());
    assert!(q.end_probe(&request).unwrap());
}

#[test]
fn probe_revocation_does_not_depend_on_receipt_write_success() {
    let (_d, mut q, request) = probe();
    q.enqueue_test(&binding(), 1, &request, TARGET, LineEpoch(2))
        .unwrap();
    q.conn.execute_batch("PRAGMA query_only=ON").unwrap();
    assert!(q.end_probe(&request).is_err());
    assert!(!q.status().unwrap().enabled);
    assert!(q.claim(&binding(), 1, LineEpoch(2)).is_err());
    q.conn.execute_batch("PRAGMA query_only=OFF").unwrap();
    assert!(q.end_probe(&request).unwrap());
    assert_eq!(
        q.test_receipt(&binding(), &request).unwrap().unwrap().state,
        State::Cancelled
    );
}

#[test]
fn probe_is_not_resumed_after_core_restart() {
    let (d, mut q, request) = probe();
    q.enqueue_test(&binding(), 1, &request, TARGET, LineEpoch(2))
        .unwrap();
    drop(q);
    let q = Queue::open(d.path(), binding()).unwrap();
    assert!(!q.status().unwrap().enabled);
    assert!(!q.probe_active());
    assert_eq!(
        q.test_receipt(&binding(), &request).unwrap().unwrap().state,
        State::Unknown
    );
    assert_eq!(q.event_cursor().unwrap().seq, "5");
}

#[test]
fn probe_rejects_an_enabled_service_stale_generation_or_binding() {
    let (_d, mut q) = enabled();
    assert!(q.begin_probe(&binding(), 1, &id(), TARGET).is_err());
    q.configure(
        &binding(),
        1,
        &id(),
        Policy {
            enabled: false,
            ..policy()
        },
        head(5),
    )
    .unwrap();
    assert!(q.begin_probe(&binding(), 1, &id(), TARGET).is_err());
    let mut wrong = binding();
    wrong.owner_generation += 1;
    assert!(q.begin_probe(&wrong, 2, &id(), TARGET).is_err());
    assert!(q.begin_probe(&binding(), 2, &id(), &id()).is_err());
    assert!(!q.status().unwrap().enabled);
}

#[test]
fn default_off_has_no_producer_read_and_cannot_claim() {
    let (_d, mut q) = queue();
    assert!(!q.status().unwrap().enabled);
    assert!(!q.status().unwrap().process_state_verified);
    assert!(matches!(
        q.ingest(&binding(), 0, head(1), Some(&message())),
        Err(Error::Disabled)
    ));
    assert!(matches!(
        q.claim(&binding(), 0, LineEpoch(2)),
        Err(Error::Disabled)
    ));
    assert_eq!(q.event_cursor().unwrap().seq, "0");
}

#[test]
fn live_line_read_is_fenced_and_failed_reads_never_reserve_a_delivery() {
    let (_d, mut q) = queue();
    assert!(matches!(
        q.claim_with_live_line(&binding(), 0, || panic!("off must not read")),
        Err(Error::Disabled)
    ));
    q.configure(&binding(), 0, &id(), policy(), head(5))
        .unwrap();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    assert!(matches!(
        q.claim_with_live_line(&binding(), 0, || panic!("stale generation must not read")),
        Err(Error::Stale)
    ));
    assert!(matches!(
        q.claim_with_live_line(&binding(), 1, || Err(Error::Storage)),
        Err(Error::Storage)
    ));
    assert_eq!(q.status().unwrap().queued, 1);
    assert_eq!(q.status().unwrap().in_flight, 0);
    assert!(q.claim(&binding(), 1, LineEpoch(2)).unwrap().is_some());
}
#[test]
fn configure_idempotency_generation_and_binding_are_exact() {
    let (_d, mut q) = queue();
    let request = id();
    assert_eq!(
        q.configure(&binding(), 0, &request, policy(), head(5))
            .unwrap(),
        1
    );
    assert_eq!(
        q.configure(&binding(), 0, &request, policy(), head(5))
            .unwrap(),
        1
    );
    assert_eq!(
        q.configure(&binding(), 0, &request, policy(), head(6))
            .unwrap(),
        1
    );
    assert_eq!(
        q.event_cursor().unwrap().seq,
        "5",
        "retry cannot move the first baseline"
    );
    assert!(matches!(
        q.configure(&binding(), 0, &request, Policy::default(), head(6)),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        q.configure(&binding(), 0, &id(), policy(), head(5)),
        Err(Error::Stale)
    ));
    let mut foreign = binding();
    foreign.owner_generation = 2;
    assert!(matches!(
        q.configure(&foreign, 1, &id(), policy(), head(5)),
        Err(Error::Forbidden)
    ));
    let mut restored = head(5);
    restored.db_epoch = id();
    assert!(matches!(
        q.configure(&binding(), 1, &id(), policy(), restored),
        Err(Error::Stale)
    ));
    q.configure(&binding(), 1, &id(), Policy::default(), head(6))
        .unwrap();
    assert!(matches!(
        q.configure(&binding(), 0, &request, policy(), head(5)),
        Err(Error::Stale)
    ));
}
#[test]
fn capture_cursor_and_all_targets_commit_together_and_overlap_sends_once() {
    let (_d, mut q) = queue();
    let mut p = policy();
    let mut duplicate = p.rules[0].clone();
    duplicate.id = id();
    duplicate.share = Share::FullText;
    p.rules.push(duplicate);
    q.configure(&binding(), 0, &id(), p, head(5)).unwrap();
    let m = message();
    assert_eq!(q.ingest(&binding(), 1, head(6), Some(&m)).unwrap(), 1);
    assert_eq!(q.ingest(&binding(), 1, head(6), Some(&m)).unwrap(), 0);
    assert_eq!(q.ingest(&binding(), 1, head(7), Some(&m)).unwrap(), 0);
    let c = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    let body = crate::model::test_https(&c.request).body.expose();
    assert!(!body.contains(&m.sender) && !body.contains("123456"));
    assert!(matches!(
        q.claim(&binding(), 1, LineEpoch(2)),
        Err(Error::Busy)
    ));
    q.finish(&binding(), &c, State::Confirmed).unwrap();
    assert!(matches!(
        q.finish(&binding(), &c, State::Confirmed),
        Err(Error::Stale)
    ));
    assert!(q.claim(&binding(), 1, LineEpoch(2)).unwrap().is_none());
    assert_eq!(q.event_cursor().unwrap().seq, "7");
    let receipt = q.receipts(0, 32).unwrap();
    assert_eq!(receipt.len(), 1);
    assert_eq!(receipt[0].state, State::Confirmed);
    assert!(q
        .receipts(receipt[0].seq.parse().unwrap(), 32)
        .unwrap()
        .is_empty());
    let text = serde_json::to_string(&receipt).unwrap();
    assert!(!receipt[0].synthetic);
    for private in [
        "synthetic sender",
        "synthetic time",
        "synthetic-bearer",
        "example.invalid",
        "123456",
    ] {
        assert!(!text.contains(private));
    }
    let payload: Option<String> = q
        .conn
        .query_row("SELECT request FROM jobs", [], |r| r.get(0))
        .unwrap();
    assert!(payload.is_none());
}
#[test]
fn binary_and_duplicate_candidates_never_enter_outbox() {
    let (_d, mut q) = enabled();
    let mut m = message();
    m.binary = true;
    assert_eq!(q.ingest(&binding(), 1, head(6), Some(&m)).unwrap(), 0);
    m.binary = false;
    m.duplicate_candidate = true;
    assert_eq!(q.ingest(&binding(), 1, head(7), Some(&m)).unwrap(), 0);
    assert!(q.receipts(0, 32).unwrap().is_empty());
    assert_eq!(q.event_cursor().unwrap().seq, "7");
}
#[test]
fn disabling_cancels_only_unsent_and_fences_late_result() {
    let (_d, mut q) = enabled();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    q.ingest(&binding(), 1, head(7), Some(&message())).unwrap();
    let c = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    q.configure(&binding(), 1, &id(), Policy::default(), head(7))
        .unwrap();
    let r = q.receipts(0, 32).unwrap();
    assert_eq!(r[0].state, State::Unknown);
    assert_eq!(r[1].state, State::Cancelled);
    assert!(matches!(
        q.finish(&binding(), &c, State::Confirmed),
        Err(Error::Stale)
    ));
    assert!(matches!(
        q.claim(&binding(), 2, LineEpoch(2)),
        Err(Error::Disabled)
    ));
    q.configure(&binding(), 2, &id(), policy(), head(10))
        .unwrap();
    assert!(q.claim(&binding(), 3, LineEpoch(2)).unwrap().is_none());
    assert_eq!(q.status().unwrap().unknown, 1);
    assert_eq!(
        q.prune_terminal(&binding(), 3, i64::MAX, |_| panic!("cancelled job"))
            .unwrap(),
        1
    );
    assert_eq!(q.receipts(0, 32).unwrap()[0].state, State::Unknown);
}
#[test]
fn crash_after_mark_before_ack_is_unknown_and_never_reclaimed() {
    let (d, mut q) = enabled();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    let c = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    drop(q);
    let mut q = Queue::open(d.path(), binding()).unwrap();
    assert_eq!(q.status().unwrap().unknown, 1);
    assert!(q.claim(&binding(), 1, LineEpoch(2)).unwrap().is_none());
    assert!(matches!(
        q.finish(&binding(), &c, State::Confirmed),
        Err(Error::Stale)
    ));
}
fn copy_private(from: &Path, to: &Path, name: &str) {
    fs::copy(from.join(name), to.join(name)).unwrap();
    fs::set_permissions(to.join(name), fs::Permissions::from_mode(0o600)).unwrap();
}
#[test]
fn power_cut_during_a_commit_restores_the_last_complete_queue() {
    const DB: &str = "outbox.sqlite3";
    let (d, mut q) = enabled();
    // The claim must be durable, not only atomic, before a request is sent.
    let sync: i64 = q
        .conn
        .pragma_query_value(None, "synchronous", |r| r.get(0))
        .unwrap();
    assert_eq!(sync, 3, "journal unlink must be synced");
    for seq in 6..10 {
        let mut m = message();
        m.body = "x".repeat(3000);
        q.ingest(&binding(), 1, head(seq), Some(&m)).unwrap();
    }
    let committed = fs::read(d.path().join(DB)).unwrap();
    // Force dirty pages into the file while the transaction is still open.
    q.conn
        .execute_batch("PRAGMA cache_size=1;BEGIN IMMEDIATE;")
        .unwrap();
    q.conn
        .execute(
            "UPDATE jobs SET state='failed',request=hex(randomblob(9000))",
            [],
        )
        .unwrap();
    q.conn.execute("UPDATE meta SET cursor=99", []).unwrap();
    q.conn.cache_flush().unwrap();
    let journal = "outbox.sqlite3-journal";
    let written = fs::read(d.path().join(DB)).unwrap();
    assert_ne!(written, committed);
    let page = 4096;
    // Cut after any number of changed pages, the next one torn in the middle.
    let changed: Vec<usize> = (0..written.len().div_ceil(page))
        .filter(|n| {
            let at = n * page;
            committed.get(at..at + page) != written.get(at..at + page)
        })
        .collect();
    assert!(changed.len() > 2);
    for cut in 0..=changed.len() {
        let image = directory();
        copy_private(d.path(), image.path(), DB);
        copy_private(d.path(), image.path(), journal);
        let mut bytes = committed.clone();
        bytes.resize(written.len(), 0);
        for (i, n) in changed.iter().enumerate().take(cut + 1) {
            let end = if i < cut { page } else { page / 2 };
            let at = n * page;
            bytes[at..at + end].copy_from_slice(&written[at..at + end]);
        }
        fs::write(image.path().join(DB), bytes).unwrap();
        let mut restored = Queue::open(image.path(), binding()).unwrap();
        assert_eq!(restored.event_cursor().unwrap().seq, "9");
        let status = restored.status().unwrap();
        assert_eq!((status.queued, status.failed), (4, 0), "cut {cut}");
        assert!(!image.path().join(journal).exists());
        assert!(restored
            .claim(&binding(), 1, LineEpoch(2))
            .unwrap()
            .is_some());
    }
    q.conn.execute_batch("ROLLBACK").unwrap();
}
#[test]
fn damaged_queue_is_refused_and_left_untouched() {
    let (d, mut q) = enabled();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    drop(q);
    let path = d.path().join("outbox.sqlite3");
    let good = fs::read(&path).unwrap();
    let mut torn = good.clone();
    for page in torn.chunks_mut(4096).skip(1) {
        page[..64].fill(0xff);
    }
    for bytes in [torn, good[..good.len() / 2].to_vec(), good[..100].to_vec()] {
        fs::write(&path, &bytes).unwrap();
        assert!(Queue::open(d.path(), binding()).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::write(&path, &good).unwrap();
    assert_eq!(
        Queue::open(d.path(), binding())
            .unwrap()
            .status()
            .unwrap()
            .queued,
        1
    );
}
#[test]
fn sim_change_cancels_unsent_jobs_and_empty_or_stale_line_does_not_send() {
    let (_d, mut q) = enabled();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    assert!(matches!(
        q.claim(&binding(), 1, LineEpoch(0)),
        Err(Error::Invalid)
    ));
    assert!(q.claim(&binding(), 1, LineEpoch(3)).unwrap().is_none());
    assert_eq!(q.receipts(0, 32).unwrap()[0].state, State::Cancelled);
}
#[test]
fn actual_sqlite_failure_rolls_back_jobs_and_cursor() {
    let (_d, mut q) = enabled();
    q.conn.execute_batch("CREATE TRIGGER fail_cursor BEFORE UPDATE OF cursor ON meta BEGIN SELECT RAISE(ABORT,'synthetic');END;").unwrap();
    assert!(matches!(
        q.ingest(&binding(), 1, head(6), Some(&message())),
        Err(Error::Storage)
    ));
    assert!(q.receipts(0, 32).unwrap().is_empty());
    assert_eq!(q.event_cursor().unwrap().seq, "5");
}
#[test]
fn bounded_backpressure_keeps_cursor_and_unknown_receipts() {
    let (_d, mut q) = enabled();
    for seq in 6..6 + MAX_PENDING {
        q.ingest(&binding(), 1, head(seq as u64), Some(&message()))
            .unwrap();
    }
    let before = q.event_cursor().unwrap();
    assert!(matches!(
        q.ingest(&binding(), 1, head(300), Some(&message())),
        Err(Error::Full)
    ));
    assert_eq!(q.event_cursor().unwrap().seq, before.seq);
    // Skipped events can advance even when the queue is full.
    q.ingest(&binding(), 1, head(300), None).unwrap();
    assert_eq!(q.status().unwrap().queued, MAX_PENDING);
}

#[test]
fn receipt_capacity_rejects_new_jobs_and_owner_pruning_never_removes_unknown() {
    let (_d, mut q) = enabled();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    q.finish(&binding(), &claim, State::Unknown).unwrap();
    // Populate terminal history in one fixture transaction. Admission and
    // pruning below are the real queue API, not a replacement counter.
    let tx = q.conn.transaction().unwrap();
    for _ in 1..MAX_RECEIPTS {
        tx.execute("INSERT INTO jobs(id,message_id,target_id,rule_id,generation,line,state,request) VALUES(?,?,?,?,1,2,'confirmed',NULL)",params![id(),id(),TARGET,RULE]).unwrap();
    }
    tx.commit().unwrap();
    let before = q.event_cursor().unwrap();
    let sms = message();
    assert!(matches!(
        q.ingest(&binding(), 1, head(7), Some(&sms)),
        Err(Error::Full)
    ));
    assert_eq!(q.event_cursor().unwrap().seq, before.seq);
    assert_eq!(q.status().unwrap().unknown, 1);
    assert_eq!(q.status().unwrap().queued, 0);
    assert_eq!(
        q.prune_terminal(&binding(), 1, i64::MAX, |ids| {
            assert_eq!(ids.len(), MAX_RECEIPTS - 1);
            Ok(())
        })
        .unwrap(),
        MAX_RECEIPTS - 1
    );
    assert_eq!(q.receipts(0, 32).unwrap()[0].id, claim.id);
    assert_eq!(q.receipts(0, 32).unwrap()[0].state, State::Unknown);
    assert_eq!(q.ingest(&binding(), 1, head(7), Some(&sms)).unwrap(), 1);
    assert_eq!(q.status().unwrap().unknown, 1);
    assert_eq!(q.status().unwrap().queued, 1);
}

#[test]
fn real_sqlite_full_rolls_back_new_payload_and_cursor_without_losing_unknown() {
    let (_d, mut q) = queue();
    let mut full = policy();
    full.rules[0].share = Share::FullText;
    q.configure(&binding(), 0, &id(), full, head(5)).unwrap();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    q.finish(&binding(), &claim, State::Unknown).unwrap();
    let pages: i64 = q
        .conn
        .pragma_query_value(None, "page_count", |r| r.get(0))
        .unwrap();
    assert_eq!(
        q.conn
            .pragma_query_value::<i64, _>(None, "freelist_count", |r| r.get(0))
            .unwrap(),
        0
    );
    q.conn.pragma_update(None, "max_page_count", pages).unwrap();
    let engine = q
        .conn
        .execute("CREATE TABLE synthetic_full_probe(value BLOB)", [])
        .unwrap_err();
    assert_eq!(
        engine.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DiskFull)
    );
    let mut sms = message();
    sms.body = "a".repeat(4096);
    let before = q.event_cursor().unwrap();
    assert!(matches!(
        q.ingest(&binding(), 1, head(7), Some(&sms)),
        Err(Error::Full)
    ));
    assert_eq!(q.event_cursor().unwrap().seq, before.seq);
    assert_eq!(q.status().unwrap().queued, 0);
    assert_eq!(q.receipts(0, 32).unwrap()[0].state, State::Unknown);
    assert_eq!(
        q.conn
            .query_row::<String, _, _>("SELECT request FROM jobs WHERE id=?", [&claim.id], |r| r
                .get(0))
            .unwrap(),
        serde_json::to_string(&claim.request).unwrap()
    );
    q.conn.pragma_update(None, "max_page_count", 8192).unwrap();
    assert_eq!(q.ingest(&binding(), 1, head(7), Some(&sms)).unwrap(), 1);
    assert_eq!(q.status().unwrap().unknown, 1);
    assert_eq!(q.status().unwrap().queued, 1);
}

#[test]
#[ignore = "requires tools/test-forwarding-storage-full.py with a bounded private tmpfs"]
fn real_filesystem_enospc_preserves_unknown_and_cursor_then_recovers_once() {
    use std::io::Write;
    let root = std::path::PathBuf::from(
        std::env::var_os("RUSTSIMHUB_TEST_FULL_FS").expect("isolated fixture path required"),
    );
    assert_eq!(root.canonicalize().unwrap(), root);
    assert_eq!(root.file_name().unwrap(), "full");
    assert_eq!(
        root.parent().unwrap().parent().unwrap(),
        Path::new("/var/tmp")
    );
    assert!(root
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("rustsimhub-forwarding-full-"));
    assert_eq!(
        rustix::fs::statfs(&root).unwrap().f_type,
        0x0102_1994,
        "only tmpfs may be filled"
    );
    let capacity = fs2::statvfs(&root).unwrap().total_space();
    assert!(
        (1024 * 1024..=2 * 1024 * 1024).contains(&capacity),
        "refuse an unbounded filesystem"
    );
    assert_eq!(rustix::process::geteuid().as_raw(), 65534);
    let status = fs::read_to_string("/proc/self/status").unwrap();
    for (key, value) in [
        ("CapEff:", "0000000000000000"),
        ("CapPrm:", "0000000000000000"),
        ("CapAmb:", "0000000000000000"),
        ("NoNewPrivs:", "1"),
    ] {
        assert_eq!(
            status
                .lines()
                .find_map(|l| l.strip_prefix(key))
                .unwrap()
                .trim(),
            value
        );
    }
    let d = tempfile::Builder::new()
        .prefix("outbox-")
        .tempdir_in(&root)
        .unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let mut q = Queue::open(d.path(), binding()).unwrap();
    let mut p = policy();
    p.rules[0].share = Share::FullText;
    q.configure(&binding(), 0, &id(), p, head(5)).unwrap();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    let old = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    q.finish(&binding(), &old, State::Unknown).unwrap();
    let before = q.event_cursor().unwrap();
    let old_payload = serde_json::to_string(&old.request).unwrap();
    let filler_path = root.join("synthetic-filler");
    let mut filler = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&filler_path)
        .unwrap();
    let block = [0u8; 65536];
    let mut written = 0u64;
    loop {
        assert!(
            written <= capacity,
            "filler cannot exceed verified small capacity"
        );
        match filler.write(&block) {
            Ok(n) => {
                assert!(n > 0);
                written += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                assert_eq!(
                    e.raw_os_error(),
                    Some(28),
                    "must actually observe OS ENOSPC"
                );
                break;
            }
        }
    }
    assert_eq!(fs2::statvfs(&root).unwrap().available_space(), 0);
    let mut sms = message();
    sms.body = "a".repeat(4096);
    assert!(matches!(
        q.ingest(&binding(), 1, head(7), Some(&sms)),
        Err(Error::Full | Error::Storage)
    ));
    assert_eq!(q.event_cursor().unwrap().seq, before.seq);
    assert_eq!(q.status().unwrap().queued, 0);
    assert_eq!(q.receipts(0, 32).unwrap()[0].state, State::Unknown);
    assert_eq!(
        q.conn
            .query_row::<String, _, _>("SELECT request FROM jobs WHERE id=?", [&old.id], |r| r
                .get(0))
            .unwrap(),
        old_payload
    );
    drop(filler);
    fs::remove_file(filler_path).unwrap();
    assert_eq!(q.ingest(&binding(), 1, head(7), Some(&sms)).unwrap(), 1);
    assert_eq!(q.ingest(&binding(), 1, head(7), Some(&sms)).unwrap(), 0);
    let next = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    assert!(crate::model::test_https(&next.request)
        .body
        .expose()
        .contains(&sms.body));
    q.finish(&binding(), &next, State::Confirmed).unwrap();
    assert!(q.claim(&binding(), 1, LineEpoch(2)).unwrap().is_none());
    assert_eq!(q.status().unwrap().unknown, 1);
    assert_eq!(q.event_cursor().unwrap().seq, "7");
    println!(
        "BOUNDED_TMPFS_ENOSPC_PASSED capacity={capacity} uid=65534 errno=28 unknown_preserved=true cursor_preserved=true recovery_once=true"
    );
}
#[test]
fn rejects_foreign_owner_unsafe_files_and_second_writer() {
    let (d, q) = queue();
    assert!(matches!(Queue::open(d.path(), binding()), Err(Error::Busy)));
    drop(q);
    let mut b = binding();
    b.device_key = [3; 32];
    assert!(matches!(Queue::open(d.path(), b), Err(Error::Forbidden)));
    let other = directory();
    std::os::unix::fs::symlink(
        d.path().join("outbox.sqlite3"),
        other.path().join("outbox.sqlite3"),
    )
    .unwrap();
    assert!(Queue::open(other.path(), binding()).is_err());
    let other = directory();
    fs::hard_link(
        d.path().join("outbox.sqlite3"),
        other.path().join("outbox.sqlite3"),
    )
    .unwrap();
    assert!(matches!(
        Queue::open(other.path(), binding()),
        Err(Error::Forbidden)
    ));
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        Queue::open(d.path(), binding()),
        Err(Error::Forbidden)
    ));
}
#[test]
fn wrong_attempt_cannot_ack_or_prune_unconfirmed_payload() {
    let (_d, mut q) = enabled();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    let mut c = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    let old = c.attempt_id.clone();
    c.attempt_id = id();
    assert!(matches!(
        q.finish(&binding(), &c, State::Confirmed),
        Err(Error::Stale)
    ));
    c.attempt_id = old;
    q.finish(&binding(), &c, State::Unknown).unwrap();
    assert_eq!(
        q.prune_terminal(&binding(), 1, i64::MAX, |_| panic!("no confirmed SMS"))
            .unwrap(),
        0
    );
    let payload: Option<String> = q
        .conn
        .query_row("SELECT request FROM jobs", [], |r| r.get(0))
        .unwrap();
    assert!(payload.is_some());
}
#[test]
fn real_business_event_tail_skips_history_preserves_restart_and_sim_candidates() {
    use rustsimhub_storage::{IncomingSms, LineObservation, LineStatus, Store};
    let business = directory();
    let s = Store::open(business.path()).unwrap();
    let h = s.handle();
    let observed = |backend: &str| {
        h.observe_line(LineObservation {
            backend: backend.into(),
            fingerprint: Some([4; 32]),
            status: LineStatus::Ready,
        })
        .unwrap()
        .line
    };
    let line = observed("synthetic-modem-1");
    let input = |line, source: &str, text: &str| IncomingSms {
        line,
        source: source.into(),
        sender: "synthetic".into(),
        timestamp: "synthetic time".into(),
        text: text.into(),
        data: vec![],
    };
    h.receive_sms(input(line, "old", "old history")).unwrap();
    let tail = h.inbox_event_head().unwrap();
    let mut b = binding();
    b.realm = tail.db_epoch.clone();
    let outbox = directory();
    let mut q = Queue::open(outbox.path(), b.clone()).unwrap();
    q.configure(&b, 0, &id(), policy(), tail).unwrap();
    assert_eq!(q.capture(&b, 1, &h).unwrap(), 0);
    let received = h
        .receive_sms(input(line, "new", "new synthetic content"))
        .unwrap();
    assert_eq!(q.capture(&b, 1, &h).unwrap(), 1);
    assert_eq!(q.capture(&b, 1, &h).unwrap(), 0);
    assert_eq!(q.receipts(0, 32).unwrap()[0].message_id, received.id);
    drop(q);
    let mut q = Queue::open(outbox.path(), b.clone()).unwrap();
    assert_eq!(q.capture(&b, 1, &h).unwrap(), 0);
    let next = observed("synthetic-modem-2");
    assert_ne!(next, line);
    let candidate = h
        .receive_sms(input(next, "reobserved", "new synthetic content"))
        .unwrap();
    assert!(candidate.duplicate_candidate.is_some());
    assert_eq!(q.capture(&b, 1, &h).unwrap(), 0);
    assert!(q.claim(&b, 1, next).unwrap().is_none());
    assert_eq!(q.receipts(0, 32).unwrap()[0].state, State::Cancelled);
}
#[test]
fn unknown_provider_acknowledgements_and_json_escaping_are_not_delivery_success() {
    let mut p = policy();
    p.rules[0].share = Share::FullText;
    let m = message();
    let request = prepare(&p.targets[0], &p.rules[0], &m, &id()).unwrap();
    assert!(crate::model::test_https(&request).acknowledged(204, b""));
    assert!(!crate::model::test_https(&request).acknowledged(503, b""));
    let value: serde_json::Value =
        serde_json::from_str(crate::model::test_https(&request).body.expose()).unwrap();
    assert_eq!(value["text"], m.body);
    for destination in [
        Destination::Bark {
            server: "https://example.invalid".into(),
            key: Secret::new("synthetic-key".into()),
        },
        Destination::Telegram {
            bot_token: Secret::new("123:synthetic_token".into()),
            chat_id: Secret::new("synthetic-chat".into()),
        },
    ] {
        let target = Target {
            id: TARGET.into(),
            destination,
        };
        let r = prepare(&target, &p.rules[0], &m, &id()).unwrap();
        assert!(!crate::model::test_https(&r).acknowledged(200, br#"{"ok":false,"code":500}"#));
        assert!(crate::model::test_https(&r).acknowledged(200, br#"{"ok":true,"code":200}"#));
        assert!(!crate::model::test_https(&r).acknowledged(200, b"not json"));
    }
}
#[test]
fn rejects_unsafe_destinations_and_unbounded_rules_before_config_commit() {
    for url in [
        "http://example.invalid",
        "https://user:password@example.invalid",
        "https://example.invalid/#fragment",
        "https://example.invalid/\r\nHeader:value",
        "https://example.invalid:0/",
    ] {
        assert!(
            Destination::Webhook {
                url: Secret::new(url.into()),
                bearer: None
            }
            .validate()
            .is_err(),
            "{url}"
        );
    }
    let (_d, mut q) = queue();
    let mut p = policy();
    p.rules[0].targets.push(TARGET.into());
    assert!(q.configure(&binding(), 0, &id(), p, head(5)).is_err());
    assert_eq!(q.status().unwrap().generation, 0);
    let mut p = policy();
    p.targets.push(Target {
        id: TARGET.into(),
        destination: Destination::Webhook {
            url: Secret::new("https://example.invalid/".into()),
            bearer: None,
        },
    });
    assert!(p.validate().is_err());
    let mut p = policy();
    p.rules[0].body_contains = Some("x".repeat(257));
    assert!(p.validate().is_err());
}

#[test]
fn disabled_capture_never_reads_even_a_stopped_business_actor() {
    let business = directory();
    let s = rustsimhub_storage::Store::open(business.path()).unwrap();
    let h = s.handle();
    drop(s);
    let (_d, mut q) = queue();
    assert!(matches!(q.capture(&binding(), 0, &h), Err(Error::Disabled)));
}
#[test]
fn configuration_cannot_rewind_cursor_or_replay_evicted_old_request() {
    let (_d, mut q) = queue();
    let first = id();
    q.configure(&binding(), 0, &first, policy(), head(5))
        .unwrap();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    assert!(matches!(
        q.configure(&binding(), 1, &id(), Policy::default(), head(5)),
        Err(Error::Stale)
    ));
    for g in 1..66 {
        q.configure(&binding(), g, &id(), Policy::default(), head(6))
            .unwrap();
    }
    assert!(matches!(
        q.configure(&binding(), 0, &first, policy(), head(5)),
        Err(Error::Stale)
    ));
    let count: i64 = q
        .conn
        .query_row("SELECT count(*) FROM requests", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 64);
}
#[test]
fn recipient_insert_failure_rolls_back_entire_fanout_and_cursor() {
    let (_d, mut q) = queue();
    let mut p = policy();
    let other = id();
    p.targets.push(Target {
        id: other.clone(),
        destination: Destination::Webhook {
            url: Secret::new("https://example.invalid/second".into()),
            bearer: None,
        },
    });
    p.rules[0].targets.push(other.clone());
    q.configure(&binding(), 0, &id(), p, head(5)).unwrap();
    q.conn.execute_batch(&format!("CREATE TRIGGER fail_second BEFORE INSERT ON jobs WHEN NEW.target_id='{other}' BEGIN SELECT RAISE(ABORT,'synthetic');END;")).unwrap();
    assert!(matches!(
        q.ingest(&binding(), 1, head(6), Some(&message())),
        Err(Error::Storage)
    ));
    assert!(q.receipts(0, 32).unwrap().is_empty());
    assert_eq!(q.event_cursor().unwrap().seq, "5");
}
#[test]
fn failed_configuration_transaction_never_claims_the_process_has_stopped() {
    let (_d, mut q) = enabled();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    q.conn.execute_batch("CREATE TRIGGER fail_policy BEFORE UPDATE OF policy ON meta BEGIN SELECT RAISE(ABORT,'synthetic');END;").unwrap();
    assert!(matches!(
        q.configure(&binding(), 1, &id(), Policy::default(), head(6)),
        Err(Error::Storage)
    ));
    let s = q.status().unwrap();
    assert!(s.enabled);
    assert!(!s.process_state_verified);
    assert_eq!(s.generation, 1);
    assert_eq!(s.queued, 1);
}
#[test]
fn selectors_and_provider_notice_modes_do_not_leak_full_text_by_default() {
    let mut p = policy();
    let m = message();
    p.rules[0].sender_equals = Some("different".into());
    assert!(!p.rules[0].matches(&m));
    p.rules[0].sender_equals = Some(m.sender.clone());
    p.rules[0].body_contains = Some("123456".into());
    assert!(p.rules[0].matches(&m));
    p.rules[0].line = Some(LineEpoch(9));
    assert!(!p.rules[0].matches(&m));
    p.rules[0].line = None;
    for destination in [
        Destination::Bark {
            server: "https://example.invalid".into(),
            key: Secret::new("synthetic-key".into()),
        },
        Destination::Telegram {
            bot_token: Secret::new("123:synthetic_token".into()),
            chat_id: Secret::new("synthetic-chat".into()),
        },
    ] {
        let r = prepare(
            &Target {
                id: TARGET.into(),
                destination,
            },
            &p.rules[0],
            &m,
            &id(),
        )
        .unwrap();
        assert!(
            !crate::model::test_https(&r)
                .body
                .expose()
                .contains("123456")
                && !crate::model::test_https(&r)
                    .body
                    .expose()
                    .contains(&m.sender)
        );
    }
}

#[test]
fn maximum_telegram_body_remains_complete_and_disables_link_previews() {
    let mut p = policy();
    p.rules[0].share = Share::FullText;
    let mut m = message();
    m.body = "x".repeat(4096);
    let target = Target {
        id: TARGET.into(),
        destination: Destination::Telegram {
            bot_token: Secret::new("123:synthetic_token".into()),
            chat_id: Secret::new("synthetic-chat".into()),
        },
    };
    let r = prepare(&target, &p.rules[0], &m, &id()).unwrap();
    let v: serde_json::Value =
        serde_json::from_str(crate::model::test_https(&r).body.expose()).unwrap();
    assert_eq!(v["text"], m.body);
    assert_eq!(v["link_preview_options"]["is_disabled"], true);
    assert!(v.get("parse_mode").is_none());
}

#[test]
fn existing_store_accepted_sender_and_control_text_cannot_block_following_sms() {
    use rustsimhub_storage::{IncomingSms, LineObservation, LineStatus, Store};
    let business = directory();
    let s = Store::open(business.path()).unwrap();
    let h = s.handle();
    let line = h
        .observe_line(LineObservation {
            backend: "synthetic-modem".into(),
            fingerprint: Some([11; 32]),
            status: LineStatus::Ready,
        })
        .unwrap()
        .line;
    let tail = h.inbox_event_head().unwrap();
    let mut b = binding();
    b.realm = tail.db_epoch.clone();
    let outbox = directory();
    let mut q = Queue::open(outbox.path(), b.clone()).unwrap();
    q.configure(&b, 0, &id(), policy(), tail).unwrap();
    for (source, sender, body) in [
        ("first", "x".repeat(256), "合成\\n\0文本"),
        ("second", "synthetic".into(), "following synthetic SMS"),
    ] {
        h.receive_sms(IncomingSms {
            line,
            source: source.into(),
            sender,
            timestamp: "synthetic time".into(),
            text: body.into(),
            data: vec![],
        })
        .unwrap();
    }
    assert_eq!(q.capture(&b, 1, &h).unwrap(), 2);
    assert_eq!(q.receipts(0, 32).unwrap().len(), 2);
}

#[test]
fn synthetic_test_is_single_target_idempotent_and_survives_pruning_and_restart() {
    let (d, mut q) = enabled();
    let before = q.event_cursor().unwrap();
    let request = id();
    let receipt = q
        .enqueue_test(&binding(), 1, &request, TARGET, LineEpoch(2))
        .unwrap();
    assert!(receipt.synthetic);
    assert_eq!(receipt.id, request);
    assert_eq!(
        q.enqueue_test(&binding(), 1, &request, TARGET, LineEpoch(2))
            .unwrap()
            .id,
        request
    );
    assert_eq!(q.receipts(0, 32).unwrap().len(), 1);
    assert_eq!(q.event_cursor().unwrap().seq, before.seq);
    let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    let body: serde_json::Value =
        serde_json::from_str(crate::model::test_https(&claim.request).body.expose()).unwrap();
    assert_eq!(body["event"], "forwarding_test");
    assert_eq!(body["text"], SYNTHETIC_NOTICE);
    assert_eq!(body["test"], true);
    assert_eq!(q.status().unwrap().oldest_pending_seconds, None);
    assert!(body.get("line").is_none() && body.get("sender").is_none());
    q.finish(&binding(), &claim, State::Confirmed).unwrap();
    assert_eq!(q.status().unwrap().last_confirmed_at, None);
    assert_eq!(q.status().unwrap().sms_today["confirmed"], 0);
    let test_id: String = q
        .conn
        .query_row("SELECT message_id FROM jobs WHERE id=?", [&claim.id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(q.sms_delivery(&test_id).unwrap(), (false, false));
    assert_eq!(
        q.prune_terminal(&binding(), 1, i64::MAX, |_| panic!("no confirmed SMS"))
            .unwrap(),
        0
    );
    drop(q);
    let mut q = Queue::open(d.path(), binding()).unwrap();
    assert_eq!(
        q.enqueue_test(&binding(), 1, &request, TARGET, LineEpoch(2))
            .unwrap()
            .state,
        State::Confirmed
    );
    assert!(q.claim(&binding(), 1, LineEpoch(2)).unwrap().is_none());
    assert!(matches!(
        q.enqueue_test(&binding(), 1, &request, &id(), LineEpoch(2)),
        Err(Error::Conflict)
    ));
    q.configure(&binding(), 1, &id(), policy(), head(5))
        .unwrap();
    assert!(matches!(
        q.enqueue_test(&binding(), 1, &request, TARGET, LineEpoch(2)),
        Err(Error::Stale)
    ));
    assert_eq!(
        q.prune_terminal(&binding(), 2, i64::MAX, |_| panic!("synthetic test"))
            .unwrap(),
        1
    );
    assert!(q.test_receipt(&binding(), &request).unwrap().is_none());
    assert!(q
        .enqueue_test(&binding(), 1, &request, TARGET, LineEpoch(2))
        .is_err());
}

#[test]
fn synthetic_test_has_a_bounded_generation_history_and_keeps_unknown() {
    let (_d, mut q) = enabled();
    for _ in 0..64 {
        q.enqueue_test(&binding(), 1, &id(), TARGET, LineEpoch(2))
            .unwrap();
    }
    assert!(matches!(
        q.enqueue_test(&binding(), 1, &id(), TARGET, LineEpoch(2)),
        Err(Error::Full)
    ));
    let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    q.finish(&binding(), &claim, State::Unknown).unwrap();
    q.configure(&binding(), 1, &id(), policy(), head(5))
        .unwrap();
    assert_eq!(
        q.prune_terminal(&binding(), 2, i64::MAX, |_| panic!("synthetic test"))
            .unwrap(),
        63
    );
    assert_eq!(
        q.test_receipt(&binding(), &claim.id)
            .unwrap()
            .unwrap()
            .state,
        State::Unknown
    );
    assert!(q.claim(&binding(), 2, LineEpoch(2)).unwrap().is_none());
    let mut foreign = binding();
    foreign.owner_generation += 1;
    assert!(q
        .enqueue_test(&foreign, 2, &id(), TARGET, LineEpoch(2))
        .is_err());
    assert!(q.test_receipt(&foreign, &claim.id).is_err());
    assert!(q
        .enqueue_test(&binding(), 2, &id(), TARGET, LineEpoch(0))
        .is_err());
    assert!(q
        .enqueue_test(&binding(), 2, &id(), &id(), LineEpoch(2))
        .is_err());
    let mut disabled = policy();
    disabled.enabled = false;
    q.configure(&binding(), 2, &id(), disabled, head(5))
        .unwrap();
    assert!(matches!(
        q.enqueue_test(&binding(), 3, &id(), TARGET, LineEpoch(2)),
        Err(Error::Disabled)
    ));
}

#[cfg(not(feature = "smtp-production-candidate"))]
#[test]
fn legacy_outbox_selection_preserves_confirmed_unknown_and_interrupted_attempts() {
    use crate::OutboxCompatibilityAssessment::{MigrationRequired, ReadWrite};
    for version in [1, 2, 3] {
        let (directory, mut q) = enabled();
        let mut attempts = Vec::new();
        for (offset, state) in [Some(State::Confirmed), Some(State::Unknown), None]
            .into_iter()
            .enumerate()
        {
            q.ingest(&binding(), 1, head(6 + offset as u64), Some(&message()))
                .unwrap();
            let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
            if let Some(state) = state {
                q.finish(&binding(), &claim, state).unwrap();
            }
            attempts.push(claim);
        }
        if version < 3 {
            q.conn.execute_batch("DROP TABLE history_batches").unwrap();
        }
        if version == 1 {
            q.conn
                .execute_batch("ALTER TABLE jobs DROP COLUMN purpose")
                .unwrap();
        }
        q.conn.pragma_update(None, "user_version", version).unwrap();
        drop(q);
        let probe = inspect_outbox(directory.path()).unwrap();
        assert_eq!(
            probe.assessment().unwrap(),
            if version == 3 {
                ReadWrite
            } else {
                MigrationRequired
            }
        );
        drop(probe);
        for _ in 0..2 {
            let mut q = Queue::open(directory.path(), binding()).unwrap();
            let receipts = q.receipts(0, 16).unwrap();
            assert_eq!(receipts.len(), 3);
            assert_eq!(q.event_cursor().unwrap().seq, "8");
            assert!(q.claim(&binding(), 1, LineEpoch(2)).unwrap().is_none());
            for (index, (receipt, attempt)) in receipts.iter().zip(&attempts).enumerate() {
                assert_eq!(receipt.id, attempt.id);
                assert_eq!(
                    receipt.state,
                    if index == 0 {
                        State::Confirmed
                    } else {
                        State::Unknown
                    }
                );
                assert!(q.finish(&binding(), attempt, State::Confirmed).is_err());
            }
        }
        let current = inspect_outbox(directory.path()).unwrap();
        assert_eq!(current.version().format, 3);
        assert_eq!(current.assessment().unwrap(), ReadWrite);
    }
}

#[cfg(not(feature = "smtp-production-candidate"))]
#[test]
fn format_one_migrates_only_after_binding_validation_preserving_sms_and_unknown() {
    let (d, mut q) = enabled();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    let payload = crate::model::test_https(&claim.request)
        .body
        .expose()
        .to_owned();
    q.conn
        .execute_batch("ALTER TABLE jobs DROP COLUMN purpose; PRAGMA user_version=1;")
        .unwrap();
    drop(q);
    let mut foreign = binding();
    foreign.owner_generation += 1;
    assert!(Queue::open(d.path(), foreign).is_err());
    let c = Connection::open(d.path().join("outbox.sqlite3")).unwrap();
    assert_eq!(
        c.pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        1
    );
    drop(c);
    let q = Queue::open(d.path(), binding()).unwrap();
    assert_eq!(
        q.conn
            .pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        FORMAT
    );
    assert_eq!(q.event_cursor().unwrap().seq, "6");
    let receipts = q.receipts(0, 32).unwrap();
    assert!(!receipts[0].synthetic);
    assert_eq!(receipts[0].state, State::Unknown);
    assert_eq!(
        q.conn
            .query_row::<String, _, _>("SELECT request FROM jobs WHERE id=?", [&claim.id], |r| r
                .get(0))
            .unwrap(),
        serde_json::to_string(&claim.request).unwrap()
    );
    assert!(payload.contains("sms_received"));
}

#[cfg(not(feature = "smtp-production-candidate"))]
#[test]
fn format_two_gains_history_metadata_only_after_owner_validation_and_preserves_old_claims() {
    let (d, mut q) = enabled();
    q.ingest(&binding(), 1, head(6), Some(&message())).unwrap();
    let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    let payload = serde_json::to_string(&claim.request).unwrap();
    q.conn
        .execute_batch("DROP TABLE history_batches; PRAGMA user_version=2;")
        .unwrap();
    drop(q);
    let mut wrong = binding();
    wrong.owner_generation += 1;
    assert!(Queue::open(d.path(), wrong).is_err());
    let db = Connection::open(d.path().join("outbox.sqlite3")).unwrap();
    assert_eq!(
        db.pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        2
    );
    drop(db);
    let q = Queue::open(d.path(), binding()).unwrap();
    assert_eq!(
        q.conn
            .pragma_query_value::<i64, _>(None, "user_version", |r| r.get(0))
            .unwrap(),
        3
    );
    assert_eq!(q.receipts(0, 32).unwrap()[0].state, State::Unknown);
    assert_eq!(
        q.conn
            .query_row::<String, _, _>("SELECT request FROM jobs WHERE id=?", [claim.id], |r| r
                .get(0))
            .unwrap(),
        payload
    );
    assert_eq!(q.event_cursor().unwrap().seq, "6");
    assert_eq!(
        q.conn
            .query_row::<i64, _, _>("SELECT count(*) FROM history_batches", [], |r| r.get(0))
            .unwrap(),
        0
    );
}

#[test]
fn synthetic_provider_messages_are_explicit_fixed_content() {
    for destination in [
        Destination::Bark {
            server: "https://example.invalid/".into(),
            key: Secret::new("synthetic-key".into()),
        },
        Destination::Telegram {
            bot_token: Secret::new("1:synthetic".into()),
            chat_id: Secret::new("synthetic-chat".into()),
        },
    ] {
        let request = prepare_test(
            &Target {
                id: TARGET.into(),
                destination,
            },
            &id(),
            LineEpoch(2),
        )
        .unwrap();
        let value: serde_json::Value =
            serde_json::from_str(crate::model::test_https(&request).body.expose()).unwrap();
        assert_eq!(
            value.get("text").or_else(|| value.get("body")).unwrap(),
            SYNTHETIC_NOTICE
        );
        assert!(crate::model::test_https(&request).acknowledged(200, b"{\"code\":200,\"ok\":true}"));
    }
}

#[test]
fn clearing_the_forwarding_log_preserves_delivery_and_test_replay_receipts() {
    let (_dir, mut queue) = enabled();
    let confirmed = queue
        .enqueue_test(&binding(), 1, &id(), TARGET, LineEpoch(2))
        .unwrap();
    let pending = queue
        .enqueue_test(&binding(), 1, &id(), TARGET, LineEpoch(2))
        .unwrap();
    queue
        .conn
        .execute(
            "UPDATE jobs SET state='confirmed',request=NULL WHERE id=?",
            [&confirmed.id],
        )
        .unwrap();
    let filter = || LogFilter {
        kind: Some("test".into()),
        ..LogFilter::default()
    };
    let page = queue.log_page(filter(), None, 16).unwrap();
    assert_eq!(page.removable, 1);
    assert!(page.records[0].recorded_at.is_some());
    let through = page.through.parse().unwrap();
    let newer = queue
        .enqueue_test(&binding(), 1, &id(), TARGET, LineEpoch(2))
        .unwrap();
    queue
        .conn
        .execute(
            "UPDATE jobs SET state='failed',request=NULL WHERE id=?",
            [&newer.id],
        )
        .unwrap();
    assert_eq!(
        queue
            .clear_log(&binding(), filter(), through, None)
            .unwrap(),
        1
    );
    assert_eq!(
        queue
            .clear_log(&binding(), filter(), through, None)
            .unwrap(),
        0
    );
    let visible = queue.log_page(filter(), None, 16).unwrap();
    assert_eq!(
        visible
            .records
            .iter()
            .map(|r| r.receipt.id.clone())
            .collect::<Vec<_>>(),
        [newer.id, pending.id]
    );
    assert_eq!(
        queue
            .test_receipt(&binding(), &confirmed.id)
            .unwrap()
            .unwrap()
            .state,
        State::Confirmed
    );
    assert_eq!(queue.receipts(0, 16).unwrap().len(), 3);
}

#[test]
fn notice_keys_remain_private_and_do_not_hide_sms_with_the_same_rule_id() {
    let (dir, mut q) = queue();
    let mut p = policy();
    p.rules[0].id = NOTICE_RULE.into();
    q.configure(&binding(), 0, &id(), p, head(5)).unwrap();
    let sms = message();
    q.ingest(&binding(), 1, head(6), Some(&sms)).unwrap();
    let daily = "prepaid-daily:0123456789abcdef:2026-12-30";
    let reset = format!("prepaid-reset:0123456789abcdef:manual:{}", id());
    let enqueue = |q: &mut Queue, key: &str| {
        q.enqueue_notice(
            &binding(),
            &id(),
            key,
            TARGET,
            LineEpoch(2),
            "Reminder",
            "Synthetic",
            "prepaid",
        )
        .unwrap()
    };
    let first = enqueue(&mut q, daily);
    let second = enqueue(&mut q, &reset);
    assert_eq!(first.message_id, first.id);
    assert_eq!(enqueue(&mut q, daily).id, first.id);
    let filter = |kind: &str| LogFilter {
        kind: Some(kind.into()),
        ..LogFilter::default()
    };
    let page = q.log_page(filter("sms"), None, 16).unwrap();
    assert_eq!(page.records.len(), 1);
    let ordinary = &page.records[0].receipt;
    assert_eq!(ordinary.message_id, sms.id);
    assert!(!ordinary.notice);
    assert!(serde_json::to_value(ordinary)
        .unwrap()
        .get("notice")
        .is_none());
    assert_eq!(
        q.cancel_queued_notices(&binding(), "prepaid-daily:")
            .unwrap(),
        1
    );
    let cleared = |q: &Queue| {
        q.conn
            .query_row(
                "SELECT request IS NULL FROM jobs WHERE id=?",
                [&first.id],
                |row| row.get::<_, bool>(0),
            )
            .unwrap()
    };
    assert!(cleared(&q));
    // Simulate a cancelled reminder retained by the old writer.
    q.conn
        .execute(
            "UPDATE jobs SET request='old payload' WHERE id=?",
            [&first.id],
        )
        .unwrap();
    drop(q);
    let mut q = Queue::open(dir.path(), binding()).unwrap();
    assert!(cleared(&q));
    let records = q.receipts(0, 16).unwrap();
    assert_eq!(records.len(), 3);
    let mut reverse = q.recent_receipts(None, 16).unwrap();
    reverse.reverse();
    assert_eq!(
        serde_json::to_value(&records).unwrap(),
        serde_json::to_value(&reverse).unwrap()
    );
    assert_eq!(records[0].state, State::Queued);
    assert_eq!(records[1].state, State::Cancelled);
    assert_eq!(records[2].state, State::Queued);
    for r in &records[1..] {
        assert!(r.notice && !r.synthetic && r.call_kind.is_none());
        assert_eq!(r.message_id, r.id);
        assert_eq!(r.rule_id, NOTICE_RULE);
    }
    let page = q.log_page(filter("notice"), None, 16).unwrap();
    assert_eq!(page.records.len(), 2);
    assert_eq!(page.removable, 1);
    assert_eq!(page.records[0].receipt.message_id, second.id);
    assert_eq!(page.records[1].receipt.message_id, first.id);
    let json = serde_json::to_string(&page).unwrap();
    assert!(!json.contains("0123456789abcdef"));
    assert!(json.contains(r#""notice":true"#));
    assert_eq!(
        q.clear_log(
            &binding(),
            filter("notice"),
            page.through.parse().unwrap(),
            None
        )
        .unwrap(),
        1
    );
    assert_eq!(
        q.log_page(filter("notice"), None, 16)
            .unwrap()
            .records
            .len(),
        1
    );
    assert_eq!(enqueue(&mut q, daily).id, first.id);
    for _ in 0..2 {
        let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
        q.finish(&binding(), &claim, State::Confirmed).unwrap();
    }
    let mut saved = vec![];
    assert_eq!(
        q.prune_terminal(&binding(), 1, i64::MAX, |ids| {
            saved.extend_from_slice(ids);
            Ok(())
        })
        .unwrap(),
        3
    );
    assert_eq!(saved, [sms.id]);
}

#[test]
fn issues_are_grouped_by_line_and_leave_out_tests_and_settled_work() {
    let (_dir, queue) = enabled();
    assert!(queue.issues().unwrap().is_empty());
    let add = |line: i64, state: &str, purpose: &str, reason: Option<&str>| {
        let job = id();
        queue
            .conn
            .execute(
                "INSERT INTO jobs(id,message_id,target_id,rule_id,generation,line,state,purpose)
                 VALUES(?1,?1,?2,?2,1,?3,'queued',?4)",
                params![job, TARGET, line, purpose],
            )
            .unwrap();
        let seq = queue.conn.last_insert_rowid();
        queue
            .conn
            .execute("UPDATE jobs SET state=? WHERE seq=?", params![state, seq])
            .unwrap();
        if let Some(reason) = reason {
            queue
                .conn
                .execute(
                    "INSERT OR REPLACE INTO receipt_failure(seq,reason) VALUES(?,?)",
                    params![seq, reason],
                )
                .unwrap();
        }
        seq
    };
    add(1, "failed", "sms", None);
    add(1, "confirmed", "sms", None);
    let first = add(1, "failed", "sms", Some("connect"));
    add(2, "failed", "test", None);
    add(2, "cancelled", "sms", None);
    let second = add(2, "unknown", "sms", None);
    let issues = queue.issues().unwrap();
    let rows: Vec<_> = issues
        .iter()
        .map(|i| (i.line, i.state, i.count, i.latest_seq.clone()))
        .collect();
    assert_eq!(
        rows,
        [
            (2, State::Unknown, 1, second.to_string()),
            (1, State::Failed, 2, first.to_string())
        ]
    );
    assert_eq!(issues[1].reason, Some(crate::Failure::Connect));
    assert!(issues.iter().all(|i| i.latest_at.is_some()));
}

#[test]
fn sim_receipt_time_is_not_derived_from_attempt_or_visibility() {
    let (_d, mut q) = enabled();
    let m = message();
    q.ingest(&binding(), 1, head(6), Some(&m)).unwrap();
    let claim = q.claim(&binding(), 1, LineEpoch(2)).unwrap().unwrap();
    assert!(q.sim_delivery_times().unwrap().is_empty());
    q.finish(&binding(), &claim, State::Confirmed).unwrap();
    let rows = q.sim_delivery_times().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, m.id);
    assert_eq!(rows[0].1, 2);
    assert!(rows[0].2 > 0);
    q.conn.execute("DELETE FROM receipt_timing", []).unwrap();
    assert!(q.sim_delivery_times().unwrap().is_empty());
}
