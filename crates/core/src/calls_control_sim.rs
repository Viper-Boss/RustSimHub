// SPDX-License-Identifier: AGPL-3.0-only
//! Real worker, durable client principals and an isolated ModemManager peer.
use super::*;

fn nas_control(f: &Fixture) -> String {
    let key = SigningKey::from_bytes(&[74; 32]);
    let public = key.verifying_key().to_bytes();
    f.store
        .handle()
        .approve_client(
            f.owner.clone(),
            public,
            rustsimhub_policy::Kind::Nas,
            rustsimhub_policy::mask(&[Scope::CallsRead, Scope::CallsControl]).unwrap(),
        )
        .unwrap();
    let mut auth = f.worker.auth.lock().unwrap();
    let c = auth.login_challenge(public).unwrap();
    auth.login_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned()
}

fn commit(token: &str, operation_id: &str, lease: Option<CallLease>) -> AuthCommand {
    AuthCommand::SubmitCall {
        token: token.into(),
        operation_id: operation_id.into(),
        lease,
        urgent: false,
    }
}

#[tokio::test]
async fn nas_and_browser_compete_for_answer_or_dial_and_loser_cannot_hang_up() {
    for incoming in [true, false] {
        for nas_first in [true, false] {
            let mut f = fixture(incoming).await;
            let nas = nas_control(&f);
            let (one, two) = if nas_first {
                (&nas, &f.first)
            } else {
                (&f.first, &nas)
            };
            f.worker.refresh().await.unwrap();
            let target = f.worker.live.values().next().map(|v| v.summary.id.clone());
            let (action, payload) = if incoming {
                (CallAction::Accept, "")
            } else {
                (CallAction::Dial, "+12025550123")
            };
            let a = prepare(
                &mut f.worker,
                one,
                "op-one",
                action,
                target.clone(),
                payload,
            )
            .await;
            let b = prepare(&mut f.worker, two, "op-two", action, target, payload).await;
            let line = f.worker.binding().unwrap().context.line.0;
            let controller = &f.controller;
            let task = tokio::spawn(f.worker.run());
            let (first, second) = tokio::join!(biased;
                controller.request(commit(one,&a,None)),
                controller.request(commit(two,&b,None)),
            );
            let value = first.unwrap();
            assert_eq!(value["operation"]["state"], "submitted");
            assert!(matches!(second, Err("call_owned")));
            let lease: CallLease = serde_json::from_value(value["lease"].clone()).unwrap();
            assert_eq!(
                controller.request(commit(one, &a, None)).await.unwrap()["operation"]["state"],
                "submitted"
            );
            assert!(controller
                .request(AuthCommand::RenewCall {
                    token: two.clone(),
                    lease: lease.clone()
                })
                .await
                .is_err());
            let hangup = |token: &str| AuthCommand::PrepareCall {
                token: token.into(),
                line_epoch: line,
                idempotency_key: "close".into(),
                action: CallAction::Hangup,
                call_id: Some(lease.call_id.clone()),
                payload: String::new(),
            };
            let foreign = controller.request(hangup(two)).await.unwrap();
            assert!(controller
                .request(commit(
                    two,
                    foreign["operation"]["id"].as_str().unwrap(),
                    Some(lease.clone())
                ))
                .await
                .is_err());
            assert_eq!(f.data.hangups.load(Ordering::SeqCst), 0);
            let own = controller.request(hangup(one)).await.unwrap();
            for _ in 0..2 {
                let result = controller
                    .request(commit(
                        one,
                        own["operation"]["id"].as_str().unwrap(),
                        Some(lease.clone()),
                    ))
                    .await
                    .unwrap();
                assert_eq!(result["operation"]["state"], "submitted");
            }
            controller.shutdown();
            task.await.unwrap();
            assert_eq!(f.data.accepts.load(Ordering::SeqCst), usize::from(incoming));
            assert_eq!(f.data.starts.load(Ordering::SeqCst), usize::from(!incoming));
            assert_eq!(
                f.data.creates.load(Ordering::SeqCst),
                usize::from(!incoming)
            );
            assert_eq!(f.data.hangups.load(Ordering::SeqCst), 1);
            f.server.close().await.unwrap();
        }
    }
}

#[tokio::test]
async fn dtmf_preserves_order_without_duplicates_and_stops_on_remote_end() {
    let mut f = fixture(true).await;
    let w = &mut f.worker;
    w.refresh().await.unwrap();
    let call = w.live.values().next().unwrap().summary.id.clone();
    let id = prepare(
        w,
        &f.first,
        "accept",
        CallAction::Accept,
        Some(call.clone()),
        "",
    )
    .await;
    let result = submit(w, &f.first, &id, None).await.unwrap();
    let lease: CallLease = serde_json::from_value(result["lease"].clone()).unwrap();
    let line = w.binding().unwrap().context.line.0;
    for (i, bad) in ["", "11", "8#", "q", "９", " "].iter().enumerate() {
        assert!(w
            .process(AuthCommand::PrepareCall {
                token: f.first.clone(),
                line_epoch: line,
                idempotency_key: format!("bad-{i}"),
                action: CallAction::Dtmf,
                call_id: Some(call.clone()),
                payload: bad.to_string()
            })
            .await
            .is_err());
    }
    let keys = "00123456789*#";
    for (i, key) in keys.chars().enumerate() {
        let id = prepare(
            w,
            &f.first,
            &format!("key-{i}"),
            CallAction::Dtmf,
            Some(call.clone()),
            &key.to_string(),
        )
        .await;
        for _ in 0..2 {
            let value = submit(w, &f.first, &id, Some(lease.clone())).await.unwrap();
            assert_eq!(value["operation"]["state"], "submitted");
        }
    }
    for state in [5, 7] {
        let id = prepare(
            w,
            &f.first,
            &format!("late-{state}"),
            CallAction::Dtmf,
            Some(call.clone()),
            "1",
        )
        .await;
        f.data.state.store(state, Ordering::SeqCst);
        let value = submit(w, &f.first, &id, Some(lease.clone())).await.unwrap();
        assert_eq!(value["operation"]["state"], "cancelled");
    }
    assert_eq!(f.data.tone_values.lock().unwrap().concat(), keys);
    assert_eq!(f.data.tones.load(Ordering::SeqCst), keys.len());
    w.refresh().await.unwrap();
    assert!(w.owned.is_none());
    assert!(w
        .process(AuthCommand::RenewCall {
            token: f.first.clone(),
            lease
        })
        .await
        .is_err());
    w.cleanup(true).await;
    assert_eq!(f.data.hangups.load(Ordering::SeqCst), 0);
    f.server.close().await.unwrap();
}

#[tokio::test]
async fn remote_end_or_disappearance_releases_media_before_a_new_call() {
    for (disappears, redeemed) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut f = fixture(true).await;
        let w = &mut f.worker;
        w.media_enabled = true;
        w.refresh().await.unwrap();
        let call = w.live.values().next().unwrap().summary.id.clone();
        let id = prepare(w, &f.first, "incoming", CallAction::Accept, Some(call), "").await;
        let value = submit(w, &f.first, &id, None).await.unwrap();
        let issue = |value: &Value| AuthCommand::IssueMedia {
            token: f.first.clone(),
            lease: serde_json::from_value(value["lease"].clone()).unwrap(),
            peer_key: [7; 32],
        };
        let ticket = w.process(issue(&value)).await.unwrap();
        let ctl = &f.controller;
        let redeem = |v| {
            let c: rustsimhub_media::protocol::Credentials = serde_json::from_value(v).unwrap();
            crate::media_ipc::Action::Redeem {
                ticket: c.ticket,
                peer_key: c.peer_key,
            }
        };
        if redeemed {
            run_media_job(w, ctl.media(1, redeem(ticket.clone())))
                .await
                .unwrap();
        }
        assert!(w.media.owner.is_some());
        // Remote end can precede the browser's first audio packet.
        if disappears {
            f.data.paths.lock().unwrap().clear();
        } else {
            f.data.state.store(7, Ordering::SeqCst);
        }
        w.refresh().await.unwrap();
        assert!(w.owned.is_none());
        assert!(
            w.media.owner.is_none(),
            "ended call still reserves the media slot"
        );
        assert!(w.process(issue(&value)).await.is_err());
        f.data.paths.lock().unwrap().clear();
        retire_call_path(&f).await;
        let w = &mut f.worker;
        let next = prepare(w, &f.first, "next", CallAction::Dial, None, "+12025550199").await;
        let second = submit(w, &f.first, &next, None).await.unwrap();
        assert_ne!(value["lease"]["call_id"], second["lease"]["call_id"]);
        let new = w.process(issue(&second)).await.unwrap();
        run_media_job(w, ctl.media(2, redeem(new))).await.unwrap();
        assert!(
            run_media_job(w, ctl.media(1, crate::media_ipc::Action::Pulse))
                .await
                .is_err()
        );
        assert!(run_media_job(w, ctl.media(1, redeem(ticket)))
            .await
            .is_err());
        run_media_job(w, ctl.media(2, crate::media_ipc::Action::Pulse))
            .await
            .unwrap();
        assert_eq!(f.data.hangups.load(Ordering::SeqCst), 0);
        w.cleanup(true).await;
        assert_eq!(f.data.hangups.load(Ordering::SeqCst), 1);
        f.server.close().await.unwrap();
    }
}
