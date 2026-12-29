// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use rustsimhub_domain::CallAction;
use rustsimhub_policy::{mask, Kind, Scope};
#[test]
fn public_operation_shape_matches_browser_reconciliation_fixture() {
    let expected: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tools/fixtures/call-operation-unknown.json"
    ))
    .unwrap();
    let operation = CallOperation {
        id: "00000000-0000-4000-8000-000000000001".into(),
        call_id: Some("00000000-0000-4000-8000-000000000002".into()),
        line: LineEpoch(2),
        state: SmsState::Unknown,
    };
    assert_eq!(serde_json::to_value(operation).unwrap(), expected);
}
fn fixture() -> (
    tempfile::TempDir,
    Store,
    rustsimhub_policy::Principal,
    SendContext,
) {
    let d = super::tests::directory();
    let s = Store::open(d.path()).unwrap();
    let h = s.handle();
    let p = h.bootstrap_owner([61; 32]).unwrap();
    let line = h
        .observe_line(LineObservation {
            backend: "synthetic-calls".into(),
            fingerprint: Some([4; 32]),
            status: LineStatus::Ready,
        })
        .unwrap()
        .line;
    let b = SendContext {
        line,
        backend: "synthetic-calls".into(),
        owner: ":1.20".into(),
        modem: "/org/freedesktop/ModemManager1/Modem/0".into(),
        fingerprint: [4; 32],
    };
    (d, s, p, b)
}
fn observation(source: &str, state: i32) -> CallObservation {
    CallObservation {
        source: source.into(),
        number: "+12025550123".into(),
        direction: 2,
        state,
        reason: 0,
    }
}
#[test]
fn observed_timestamps_require_continuous_calls_and_omit_partial_history() {
    let (_d, s, _, b) = fixture();
    let h = s.handle();
    for state in [3, 4, 5, 4, 7] {
        h.observe_call(b.clone(), incoming("answered-clock", state), || true)
            .unwrap();
    }
    let id = h
        .observe_call(b.clone(), incoming("answered-clock", 7), || true)
        .unwrap()
        .id;
    let detail = h.call_detail(id).unwrap();
    assert!(detail.connected_at.unwrap() <= detail.ended_at.unwrap());
    let partial = h
        .observe_call(b.clone(), incoming("partial-clock", 3), || true)
        .unwrap();
    h.calls_unavailable(vec![partial.id.clone()]).unwrap();
    for state in [4, 7] {
        h.observe_call(b.clone(), incoming("partial-clock", state), || true)
            .unwrap();
    }
    assert!(h.call_detail(partial.id).unwrap().connected_at.is_none());
    for state in [3, 7] {
        h.observe_call(b.clone(), incoming("missed-clock", state), || true)
            .unwrap();
    }
    let today = h.daily_activity().unwrap();
    assert_eq!(today["incoming"], 3);
    assert_eq!(today["missed"], 1);
}
fn request(b: &SendContext) -> CallRequest {
    CallRequest {
        idempotency_key: "dial-a".into(),
        line: b.line,
        action: CallAction::Dial,
        call_id: None,
        payload: "+12025550123".into(),
    }
}
#[test]
fn cancellation_is_atomic_before_permit_owned_and_persistent() {
    let (d, s, p, b) = fixture();
    let h = s.handle();
    let op = h
        .prepare_call(request(&b), p.clone(), b.clone(), || true)
        .unwrap();
    let foreign = h
        .approve_client(
            p.clone(),
            [71; 32],
            Kind::Client,
            mask(&[Scope::CallsControl]).unwrap(),
        )
        .unwrap();
    assert!(h.cancel_prepared_call(op.id.clone(), foreign).is_err());
    let mut stale = p.clone();
    stale.generation += 1;
    assert!(h.cancel_prepared_call(op.id.clone(), stale).is_err());
    assert_eq!(
        h.cancel_prepared_call(op.id.clone(), p.clone())
            .unwrap()
            .state,
        SmsState::Cancelled
    );
    assert_eq!(
        h.cancel_prepared_call(op.id.clone(), p.clone())
            .unwrap()
            .state,
        SmsState::Cancelled
    );
    assert!(h
        .begin_call(op.id.clone(), p.clone(), b.clone(), || true)
        .is_err());
    assert_eq!(
        h.prepare_call(request(&b), p.clone(), b.clone(), || true)
            .unwrap()
            .state,
        SmsState::Cancelled
    );
    let mut next = request(&b);
    next.idempotency_key = "next".into();
    let busy = h.prepare_call(next, p.clone(), b.clone(), || true).unwrap();
    h.begin_call(busy.id.clone(), p.clone(), b, || true)
        .unwrap();
    assert!(h.cancel_prepared_call(busy.id.clone(), p.clone()).is_err());
    h.finish_call(busy.id.clone(), p.id.clone(), SmsState::Unknown)
        .unwrap();
    assert!(h.cancel_prepared_call(busy.id, p.clone()).is_err());
    drop(s);
    let s = Store::open(d.path()).unwrap();
    assert_eq!(
        s.handle().call_operation(op.id, p).unwrap().state,
        SmsState::Cancelled
    );
}
#[test]
fn calls_preserve_history_without_inventing_ended_after_disconnect_or_restart() {
    let (d, s, _p, b) = fixture();
    let h = s.handle();
    let c = h
        .observe_call(b.clone(), observation("call/1#1", 4), || true)
        .unwrap();
    assert_eq!(
        h.call_detail(c.id.clone()).unwrap().state,
        rustsimhub_domain::CallState::Active
    );
    assert_eq!(
        h.call_detail(c.id.clone()).unwrap().number.as_deref(),
        Some(observation("unused", 4).number.as_str())
    );
    let page = serde_json::to_value(h.calls(None, 32).unwrap()).unwrap();
    assert!(page["calls"][0].get("number").is_none());
    assert!(h
        .observe_call(b.clone(), observation("stale", 7), || false)
        .is_err());
    h.calls_unavailable(vec![c.id.clone()]).unwrap();
    let old = h.call_detail(c.id.clone()).unwrap();
    assert_eq!(old.modem_state, 4);
    assert_eq!(old.state, rustsimhub_domain::CallState::Reconciling);
    let reused = h
        .observe_call(b.clone(), observation("call/1#2", 3), || true)
        .unwrap();
    assert_ne!(c.id, reused.id);
    assert_eq!(h.calls(None, 32).unwrap().calls.len(), 2);
    drop(s);
    let s = Store::open(d.path()).unwrap();
    let h = s.handle();
    assert_eq!(
        h.call_detail(reused.id).unwrap().state,
        rustsimhub_domain::CallState::Reconciling
    );
    assert_eq!(h.call_events(None, 32).unwrap().events.len(), 4);
}
#[test]
fn call_actions_require_scope_current_generation_and_a_committed_unique_permit() {
    let (_d, s, p, b) = fixture();
    let h = s.handle();
    let read = h
        .approve_client(
            p.clone(),
            [62; 32],
            Kind::Client,
            mask(&[Scope::CallsRead]).unwrap(),
        )
        .unwrap();
    assert!(matches!(
        h.prepare_call(request(&b), read, b.clone(), || true),
        Err(Error::Forbidden)
    ));
    let op = h
        .prepare_call(request(&b), p.clone(), b.clone(), || true)
        .unwrap();
    assert_eq!(
        h.prepare_call(request(&b), p.clone(), b.clone(), || false)
            .unwrap()
            .id,
        op.id
    );
    let mut changed = request(&b);
    changed.payload = "+12025550124".into();
    assert!(matches!(
        h.prepare_call(changed, p.clone(), b.clone(), || true),
        Err(Error::Conflict)
    ));
    assert!(h
        .begin_call(op.id.clone(), p.clone(), b.clone(), || false)
        .is_err());
    h.begin_call(op.id.clone(), p.clone(), b.clone(), || true)
        .unwrap();
    let c = h
        .observe_call(b.clone(), observation("call/1#1", 0), || true)
        .unwrap();
    let path = "/org/freedesktop/ModemManager1/Call/1".to_owned();
    h.permit_call(
        op.id.clone(),
        p.clone(),
        b.clone(),
        c.id.clone(),
        (path.clone(), 1),
        || true,
    )
    .unwrap();
    assert!(h
        .permit_call(op.id.clone(), p.clone(), b.clone(), c.id, (path, 1), || {
            true
        })
        .is_err());
    assert!(h
        .finish_call(op.id.clone(), p.id.clone(), SmsState::Cancelled)
        .is_err());
    h.finish_call(op.id.clone(), p.id.clone(), SmsState::Unknown)
        .unwrap();
    assert!(h
        .confirm_call(op.id.clone(), p.clone(), b.clone(), || false)
        .is_err());
    h.confirm_call(op.id, p, b, || true).unwrap();
}
#[test]
fn call_transaction_failure_and_revocation_never_yield_control_permission() {
    let (_d, s, owner, b) = fixture();
    let h = s.handle();
    let p = h
        .approve_client(
            owner.clone(),
            [63; 32],
            Kind::Client,
            mask(&[Scope::CallsControl]).unwrap(),
        )
        .unwrap();
    let op = h
        .prepare_call(request(&b), p.clone(), b.clone(), || true)
        .unwrap();
    h.call(|db|{db.connection.execute_batch("CREATE TEMP TRIGGER fail_call AFTER UPDATE ON main.call_operations BEGIN SELECT RAISE(ABORT,'synthetic'); END;")?;Ok(())}).unwrap();
    assert!(h
        .begin_call(op.id.clone(), p.clone(), b.clone(), || true)
        .is_err());
    assert_eq!(
        h.call_operation(op.id.clone(), p.clone()).unwrap().state,
        SmsState::Prepared
    );
    h.call(|db| {
        db.connection.execute_batch("DROP TRIGGER fail_call;")?;
        Ok(())
    })
    .unwrap();
    h.begin_call(op.id.clone(), p.clone(), b.clone(), || true)
        .unwrap();
    h.revoke_client(owner, p.public_key).unwrap();
    assert!(h.call_operation(op.id, p).is_err());
}
#[test]
fn restart_and_sim_change_quarantine_operations_and_control_records() {
    let (d, s, p, b) = fixture();
    let h = s.handle();
    let op = h
        .prepare_call(request(&b), p.clone(), b.clone(), || true)
        .unwrap();
    h.begin_call(op.id.clone(), p.clone(), b.clone(), || true)
        .unwrap();
    drop(s);
    let s = Store::open(d.path()).unwrap();
    let h = s.handle();
    assert_eq!(
        h.call_operation(op.id.clone(), p.clone()).unwrap().state,
        SmsState::Unknown
    );
    assert!(h.begin_call(op.id, p.clone(), b.clone(), || true).is_err());
    let line = h
        .observe_line(LineObservation {
            backend: "next-call-backend".into(),
            fingerprint: Some([5; 32]),
            status: LineStatus::Ready,
        })
        .unwrap()
        .line;
    let mut next = b;
    next.line = line;
    next.backend = "next-call-backend".into();
    next.fingerprint = [5; 32];
    let mut next_request = request(&next);
    next_request.idempotency_key = "dial-b".into();
    let op = h
        .prepare_call(next_request, p.clone(), next.clone(), || true)
        .unwrap();
    h.change_line(LineEpoch(line.0 + 1)).unwrap();
    assert_eq!(
        h.call_operation(op.id, p).unwrap().state,
        SmsState::Cancelled
    );
}
#[test]
fn recent_calls_are_newest_first_counted_and_never_carry_numbers() {
    let (_d, s, _p, b) = fixture();
    let h = s.handle();
    let empty = h.calls_recent(None, 16).unwrap();
    assert!(empty.calls.is_empty());
    assert_eq!(empty.total, 0);
    assert_eq!(empty.cursor.seq, "0");
    let ids = (0..3)
        .map(|n| {
            h.observe_call(b.clone(), observation(&format!("call/{n}#1"), 7), || true)
                .unwrap()
                .id
        })
        .collect::<Vec<_>>();
    let first = h.calls_recent(None, 2).unwrap();
    assert_eq!(first.total, 3);
    assert_eq!(
        first.calls.iter().map(|c| &c.id).collect::<Vec<_>>(),
        [&ids[2], &ids[1]]
    );
    let value = serde_json::to_value(&first).unwrap();
    assert!(value["calls"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c.get("number").is_none()));
    let second = h.calls_recent(Some(first.cursor), 2).unwrap();
    assert_eq!(
        second.calls.iter().map(|c| &c.id).collect::<Vec<_>>(),
        [&ids[0]]
    );
    assert!(matches!(h.calls_recent(None, 0), Err(Error::InvalidInput)));
    let mut stale = second.cursor;
    stale.db_epoch = "other".into();
    assert!(matches!(
        h.calls_recent(Some(stale), 1),
        Err(Error::ResyncRequired)
    ));
}

#[test]
fn console_recent_preserves_recorded_terminal_history_without_restoring_control() {
    let (_directory, store, owner, b) = fixture();
    let h = store.handle();
    let ended = h
        .observe_call(b.clone(), observation("console-ended", 7), || true)
        .unwrap();
    let active = h
        .observe_call(b.clone(), observation("console-active", 4), || true)
        .unwrap();
    assert!(h
        .observe_call(b.clone(), observation("console-forged", 7), || false)
        .is_err());
    h.calls_unavailable(vec![ended.id.clone(), active.id.clone()])
        .unwrap();
    let recent = h.calls_recent(None, 32).unwrap();
    let historical = recent.calls.iter().find(|r| r.id == ended.id).unwrap();
    assert_eq!(historical.modem_state, 7);
    assert_eq!(historical.state, rustsimhub_domain::CallState::Ended);
    assert_eq!(historical.availability, "reconciling");
    assert!(
        historical.number.is_none(),
        "recent read scope must not expose numbers"
    );
    assert_eq!(
        recent
            .calls
            .iter()
            .find(|r| r.id == active.id)
            .unwrap()
            .state,
        rustsimhub_domain::CallState::Reconciling
    );
    assert_eq!(
        h.call_detail(ended.id.clone()).unwrap().state,
        rustsimhub_domain::CallState::Reconciling,
        "existing detail/control semantics are unchanged"
    );
    let mut action = request(&b);
    action.idempotency_key = "console-does-not-restore-control".into();
    action.action = CallAction::Hangup;
    action.call_id = Some(ended.id);
    action.payload.clear();
    assert!(matches!(
        h.prepare_call(action, owner, b, || true),
        Err(Error::StaleLine)
    ));
}

#[test]
fn explicit_number_lookup_is_bounded_and_fenced_while_recent_only_adds_continuous_time() {
    use rustsimhub_domain::CallReference;
    let (_dir, store, owner, context) = fixture();
    let h = store.handle();
    let observe = |name, state| {
        h.observe_call(context.clone(), observation(name, state), || true)
            .unwrap()
    };
    let row = observe("timeline", 1);
    observe("timeline", 4);
    observe("timeline", 7);
    let old = observe("incomplete", 7);
    let page = h.calls_recent(None, 16).unwrap();
    assert!(page.calls.iter().all(|c| c.number.is_none()));
    assert!(page.calls[0].connected_at.is_none() && page.calls[0].ended_at.is_none());
    let detail = h.call_detail(row.id.clone()).unwrap();
    assert!(detail.connected_at.is_some() && detail.ended_at.is_some());
    assert_eq!(page.calls[1].connected_at, detail.connected_at);
    assert_eq!(page.calls[1].ended_at, detail.ended_at);
    let realm = page.cursor.db_epoch;
    let first = CallReference {
        id: row.id.clone(),
        line: row.line,
    };
    let second = CallReference {
        id: old.id,
        line: old.line,
    };
    let records = vec![second.clone(), first.clone()];
    let lookup = |items| h.call_numbers(realm.clone(), items);
    let batch = lookup(records.clone()).unwrap();
    assert_eq!(batch[0].id, second.id);
    assert_eq!(batch[1].number, detail.number.unwrap());
    assert!(matches!(lookup(vec![]), Err(Error::InvalidInput)));
    assert!(matches!(
        lookup(vec![first.clone(); 2]),
        Err(Error::InvalidInput)
    ));
    assert!(matches!(
        h.call_numbers("foreign".into(), records.clone()),
        Err(Error::ResyncRequired)
    ));
    let mut wrong = first.clone();
    wrong.line.0 += 1;
    assert!(matches!(
        lookup(vec![second, wrong]),
        Err(Error::ResyncRequired)
    ));
    h.hide_calls(owner, vec![first.id]).unwrap();
    assert!(matches!(lookup(records), Err(Error::ResyncRequired)));
}

#[test]
fn clear_call_history_is_owner_confirmed_and_keeps_active_calls() {
    let (_dir, store, owner, context) = fixture();
    let h = store.handle();
    let ended = h
        .observe_call(context.clone(), observation("ended#1", 7), || true)
        .unwrap();
    let active = h
        .observe_call(context.clone(), observation("active#1", 4), || true)
        .unwrap();
    let snapshot = h.call_history_status(owner.clone()).unwrap();
    assert_eq!(snapshot.ended, 1);
    let late = h
        .observe_call(context, observation("late#1", 7), || true)
        .unwrap();
    assert!(h
        .hide_calls(owner.clone(), vec![ended.id.clone(), active.id.clone()])
        .is_err());
    assert!(h
        .clear_call_history(owner.clone(), snapshot.through.clone(), 2)
        .is_err());
    assert_eq!(h.calls_recent(None, 16).unwrap().total, 3);
    assert_eq!(
        h.clear_call_history(owner, snapshot.through, snapshot.ended)
            .unwrap(),
        1
    );
    let recent = h.calls_recent(None, 16).unwrap();
    assert_eq!(
        recent.calls.iter().map(|c| &c.id).collect::<Vec<_>>(),
        [&late.id, &active.id]
    );
    assert!(h.call_detail(ended.id).is_err());
}

fn incoming(source: &str, state: i32) -> CallObservation {
    CallObservation {
        direction: 1,
        ..observation(source, state)
    }
}

#[test]
fn call_notifications_have_private_durable_cursor_without_hidden_or_old_records() {
    let (d, s, p, b) = fixture();
    let h = s.handle();
    let first = h.call_notification_head().unwrap();
    assert_eq!(first.seq, "0");
    assert_eq!(first.db_epoch, h.inbox_event_head().unwrap().db_epoch);
    let mut ids = Vec::new();
    for source in ["one", "two"] {
        h.observe_call(b.clone(), incoming(source, 3), || true)
            .unwrap();
        let ended = h
            .observe_call(b.clone(), incoming(source, 7), || true)
            .unwrap();
        ids.push(ended.id);
        for state in [7, 3, 7] {
            h.observe_call(b.clone(), incoming(source, state), || true)
                .unwrap();
        }
    }
    let head = h.call_notification_head().unwrap();
    assert_eq!(head.seq, "2");
    assert!(h
        .call_notifications_after(head.clone(), 32)
        .unwrap()
        .is_empty());
    let batch = h.call_notifications_after(first.clone(), 1).unwrap();
    assert_eq!(batch.len(), 1);
    let item = &batch[0];
    assert_eq!(item.kind, CallNotificationKind::Missed);
    assert_eq!(item.id, ids[0]);
    assert_eq!(item.line, b.line);
    assert_eq!(item.number, "+12025550123");
    assert_eq!(item.timestamp.len(), 20);
    assert!(item.timestamp.ends_with('Z'));
    let mut after = first.clone();
    after.seq.clone_from(&item.seq);
    assert_eq!(
        h.call_notifications_after(after.clone(), 32).unwrap()[0].id,
        ids[1]
    );
    h.hide_calls(p, vec![ids[0].clone()]).unwrap();
    assert_eq!(
        h.call_notifications_after(first.clone(), 32).unwrap()[0].id,
        ids[1]
    );
    assert!(matches!(
        h.call_notifications_after(after.clone(), 33),
        Err(Error::InvalidInput)
    ));
    after.seq = "3".into();
    assert!(matches!(
        h.call_notifications_after(after.clone(), 1),
        Err(Error::ResyncRequired)
    ));
    after.seq = "0".into();
    after.db_epoch.clear();
    assert!(matches!(
        h.call_notifications_after(after, 1),
        Err(Error::ResyncRequired)
    ));
    drop(h);
    drop(s);
    let reopened = Store::open(d.path()).unwrap();
    let h = reopened.handle();
    assert_eq!(h.call_notification_head().unwrap().seq, head.seq);
    let batch = h.call_notifications_after(first, 32).unwrap();
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].id, ids[1]);
}

#[test]
fn call_notifications_require_known_progress_and_terminal_state() {
    let (_d, s, _, b) = fixture();
    let h = s.handle();
    for (source, states) in [
        ("ended-only", &[7, 3, 7][..]),
        ("uncertain", &[3, 0, 7]),
        ("held", &[3, 5, 7]),
        ("unknown", &[0, 7]),
    ] {
        for &state in states {
            h.observe_call(b.clone(), incoming(source, state), || true)
                .unwrap();
        }
    }
    for state in [0, 7] {
        h.observe_call(b.clone(), observation("not-dialed", state), || true)
            .unwrap();
    }
    h.observe_call(b.clone(), observation("finished", 7), || true)
        .unwrap();
    let lost = h
        .observe_call(b.clone(), incoming("lost", 3), || true)
        .unwrap();
    h.calls_unavailable(vec![lost.id]).unwrap();
    for state in [3, 7] {
        h.observe_call(b.clone(), incoming("lost", state), || true)
            .unwrap();
    }
    let from = h.call_notification_head().unwrap();
    assert_eq!(from.seq, "0");
    for state in [3, 4, 5] {
        h.observe_call(b.clone(), incoming("answered", state), || true)
            .unwrap();
    }
    assert_eq!(h.call_notification_head().unwrap().seq, "0");
    h.observe_call(b.clone(), incoming("answered", 7), || true)
        .unwrap();
    for (name, states) in [("dial", &[0, 1, 7, 7][..]), ("active", &[1, 2, 4, 7])] {
        for &state in states {
            h.observe_call(b.clone(), observation(name, state), || true)
                .unwrap();
        }
    }
    let kinds = h
        .call_notifications_after(from, 32)
        .unwrap()
        .into_iter()
        .map(|n| n.kind)
        .collect::<Vec<_>>();
    use CallNotificationKind::*;
    assert_eq!(kinds, [Answered, Outgoing, Outgoing]);
}

#[test]
fn a_waiting_second_caller_is_missed_or_answered_like_any_other() {
    let (_d, s, _, b) = fixture();
    let h = s.handle();
    let from = h.call_notification_head().unwrap();
    h.observe_call(b.clone(), incoming("current", 3), || true)
        .unwrap();
    h.observe_call(b.clone(), incoming("current", 4), || true)
        .unwrap();
    for (source, states) in [
        ("gave-up", &[6, 7][..]),
        ("rang-then-waited", &[3, 6, 7]),
        ("switched-to", &[6, 4, 7]),
    ] {
        for &state in states {
            h.observe_call(b.clone(), incoming(source, state), || true)
                .unwrap();
        }
    }
    h.observe_call(b.clone(), incoming("current", 7), || true)
        .unwrap();
    let kinds: Vec<_> = h
        .call_notifications_after(from, 32)
        .unwrap()
        .into_iter()
        .map(|n| n.kind)
        .collect();
    use CallNotificationKind::*;
    assert_eq!(kinds, [Missed, Missed, Answered, Answered]);
    // The light, the NAS list and the notices agree on the missed calls.
    let missed: Vec<_> = h
        .nas_missed(b.line.0, 0, 0)
        .unwrap()
        .0
        .into_iter()
        .map(|row| row.0)
        .collect();
    let mut lit: Vec<_> = h
        .indicator_snapshot()
        .unwrap()
        .calls
        .into_iter()
        .map(|row| row.0)
        .collect();
    lit.reverse();
    assert_eq!(lit, missed);
}

#[test]
fn call_notifications_require_positive_rejection_before_or_after_end() {
    let (_d, s, p, b) = fixture();
    let h = s.handle();
    let from = h.call_notification_head().unwrap();
    for source in ["uncertain", "late", "early", "answer", "answered"] {
        let action = if source.starts_with("answer") {
            CallAction::Accept
        } else {
            CallAction::Hangup
        };
        let call = h
            .observe_call(b.clone(), incoming(source, 3), || true)
            .unwrap();
        let op = h
            .prepare_call(
                CallRequest {
                    idempotency_key: source.into(),
                    line: b.line,
                    action,
                    call_id: Some(call.id.clone()),
                    payload: String::new(),
                },
                p.clone(),
                b.clone(),
                || true,
            )
            .unwrap();
        h.begin_call(op.id.clone(), p.clone(), b.clone(), || true)
            .unwrap();
        h.permit_call(
            op.id.clone(),
            p.clone(),
            b.clone(),
            call.id,
            ("/org/freedesktop/ModemManager1/Call/1".into(), 1),
            || true,
        )
        .unwrap();
        let before = h.call_notification_head().unwrap();
        match source {
            "early" => h
                .confirm_call(op.id.clone(), p.clone(), b.clone(), || true)
                .unwrap(),
            "uncertain" => h
                .finish_call(op.id.clone(), p.id.clone(), SmsState::Unknown)
                .unwrap(),
            "answered" => {
                h.observe_call(b.clone(), incoming(source, 4), || true)
                    .unwrap();
            }
            _ => {}
        }
        assert_eq!(h.call_notification_head().unwrap().seq, before.seq);
        h.observe_call(b.clone(), incoming(source, 7), || true)
            .unwrap();
        if matches!(source, "late" | "uncertain") {
            assert_eq!(h.call_notification_head().unwrap().seq, before.seq);
            h.confirm_call(op.id, p.clone(), b.clone(), || true)
                .unwrap();
        }
    }
    let kinds = h
        .call_notifications_after(from, 32)
        .unwrap()
        .into_iter()
        .map(|n| n.kind)
        .collect::<Vec<_>>();
    use CallNotificationKind::*;
    assert_eq!(kinds, [Rejected, Rejected, Answered]);
}

#[test]
fn call_notification_event_rolls_back_with_failed_observation() {
    let (_d, s, _, b) = fixture();
    let h = s.handle();
    h.observe_call(b.clone(), incoming("busy", 3), || true)
        .unwrap();
    h.call(|db| {
        db.connection.execute_batch("CREATE TEMP TRIGGER fail_event BEFORE INSERT ON main.call_events BEGIN SELECT RAISE(ABORT,'synthetic'); END;")?;
        Ok(())
    }).unwrap();
    assert!(h
        .observe_call(b.clone(), incoming("busy", 7), || true)
        .is_err());
    assert_eq!(h.call_notification_head().unwrap().seq, "0");
    h.call(|db| {
        db.connection.execute_batch("DROP TRIGGER fail_event")?;
        Ok(())
    })
    .unwrap();
    h.observe_call(b, incoming("busy", 7), || true).unwrap();
    assert_eq!(h.call_notification_head().unwrap().seq, "1");
}

#[test]
fn nas_missed_pages_survive_new_arrivals_and_exclude_hidden_calls() {
    let (_dir, store, _principal, binding) = fixture();
    let h = store.handle();
    let mut expected = Vec::new();
    for i in 0..30 {
        let source = format!("page-{i}");
        h.observe_call(binding.clone(), incoming(&source, 3), || true)
            .unwrap();
        let ended = h
            .observe_call(binding.clone(), incoming(&source, 7), || true)
            .unwrap();
        expected.push(ended.id);
    }
    let head = h
        .call_notifications_after(h.call_notification_head().unwrap(), 10)
        .unwrap();
    assert!(head.is_empty());
    let line = h.call_detail(expected[0].clone()).unwrap().line.0;
    let (first, before) = h.nas_missed(line, 0, 0).unwrap();
    assert_eq!(first.len(), 24);
    assert!(before > 0);
    h.observe_call(binding.clone(), incoming("new-arrival", 3), || true)
        .unwrap();
    h.observe_call(binding.clone(), incoming("new-arrival", 7), || true)
        .unwrap();
    let hidden = expected[0].clone();
    h.call(move |db| {
        db.connection
            .execute("INSERT INTO call_history_hidden(id) VALUES(?)", [&hidden])?;
        Ok(())
    })
    .unwrap();
    let (rest, next) = h.nas_missed(line, 0, before).unwrap();
    assert_eq!(rest.len(), 5);
    assert_eq!(next, 0);
    expected.reverse();
    let records: Vec<_> = first.into_iter().chain(rest).map(|row| row.0).collect();
    assert_eq!(records, expected[..29]);
    assert!(h.nas_missed(line + 1, 0, 0).unwrap().0.is_empty());
    assert!(h.nas_missed(line, 0, -1).is_err());
}

#[test]
fn incoming_number_arriving_late_keeps_the_original_call() {
    let (_d, store, _principal, binding) = fixture();
    let h = store.handle();
    let first = CallObservation {
        number: String::new(),
        ..incoming("late-number", 3)
    };
    let ringing = h.observe_call(binding.clone(), first, || true).unwrap();
    let resolved = h
        .observe_call(binding.clone(), incoming("late-number", 3), || true)
        .unwrap();
    let ended = h
        .observe_call(binding.clone(), incoming("late-number", 7), || true)
        .unwrap();
    assert_eq!(ringing.id, resolved.id);
    assert_eq!(ringing.id, ended.id);
    assert!(!h
        .call_detail(ringing.id)
        .unwrap()
        .number
        .unwrap()
        .is_empty());
    assert_eq!(
        h.observe_call(
            binding,
            CallObservation {
                number: "+12025550124".into(),
                ..incoming("late-number", 7)
            },
            || true
        )
        .err(),
        Some(Error::Conflict)
    );
}
