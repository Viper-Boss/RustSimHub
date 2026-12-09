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
fn hosted_call_journal_keeps_private_data_in_memory_and_preserves_local_history() {
    let (directory, store, owner, line) = fixture();
    let history = store.handle();
    let local = history
        .observe_call(line.clone(), observation("independent", 7), || true)
        .unwrap();
    let prepared = history
        .prepare_call(request(&line), owner.clone(), line.clone(), || true)
        .unwrap();

    history.set_volatile_call_journal(true).unwrap();
    let hosted = history
        .observe_call(
            line.clone(),
            CallObservation {
                number: "555987654321".into(),
                ..observation("hosted", 4)
            },
            || true,
        )
        .unwrap();
    let mut dial = request(&line);
    dial.payload = "555987654321".into();
    let op = history
        .prepare_call(dial, owner.clone(), line.clone(), || true)
        .unwrap();
    assert_ne!(op.id, prepared.id);
    assert!(history
        .call_operation(prepared.id.clone(), owner.clone())
        .is_err());
    assert_eq!(
        history
            .call_intent(op.id.clone(), owner.clone())
            .unwrap()
            .payload,
        "555987654321"
    );
    assert_eq!(
        history.calls_recent(None, 10).unwrap().calls[0].id,
        local.id
    );
    assert_eq!(history.call_events(None, 10).unwrap().events.len(), 1);
    assert!(history.is_local_call_record(local.id).unwrap());
    assert!(!history.is_local_call_record(hosted.id.clone()).unwrap());
    assert!(!history
        .indicator_snapshot()
        .unwrap()
        .calls
        .iter()
        .any(|(id, _, _)| *id == hosted.id));
    assert!(history.call_detail(hosted.id).is_err());
    assert!(history.set_volatile_call_journal(false).is_err());

    let spool = super::tests::directory();
    history.backup(spool.path()).unwrap();
    for entry in std::fs::read_dir(directory.path())
        .unwrap()
        .chain(std::fs::read_dir(spool.path()).unwrap())
    {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            let bytes = std::fs::read(entry.path()).unwrap();
            assert!(!bytes
                .windows(b"555987654321".len())
                .any(|window| window == b"555987654321"));
        }
    }

    history
        .observe_call(
            line.clone(),
            CallObservation {
                number: "555987654321".into(),
                ..observation("hosted", 7)
            },
            || true,
        )
        .unwrap();
    history.set_volatile_call_journal(false).unwrap();
    assert_eq!(
        history
            .call_operation(prepared.id, owner.clone())
            .unwrap()
            .state,
        SmsState::Cancelled
    );
    assert!(history.call_operation(op.id, owner).is_err());
    assert_eq!(history.calls_recent(None, 10).unwrap().total, 1);

    let standalone = history
        .observe_call(line, observation("independent-again", 7), || true)
        .unwrap();
    assert_eq!(
        history.calls_recent(None, 10).unwrap().calls[0].id,
        standalone.id
    );
    drop(history);
    drop(store);
    let reopened = Store::open(directory.path()).unwrap();
    assert_eq!(reopened.handle().calls_recent(None, 10).unwrap().total, 2);
}

#[test]
fn volatile_call_journal_cannot_discard_an_indeterminate_modem_write() {
    let (_directory, store, owner, line) = fixture();
    let handle = store.handle();
    let mut dial = request(&line);
    dial.idempotency_key = "pending-before-switch".into();
    let operation = handle
        .prepare_call(dial, owner.clone(), line.clone(), || true)
        .unwrap();
    handle
        .begin_call(operation.id.clone(), owner, line, || true)
        .unwrap();
    assert!(matches!(
        handle.set_volatile_call_journal(true),
        Err(Error::Conflict)
    ));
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
