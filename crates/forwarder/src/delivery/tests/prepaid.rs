// SPDX-License-Identifier: AGPL-3.0-only
//! Route the real bot request to a loopback TLS endpoint. No public DNS or SIM.
use super::*;
use rustsimhub_storage::{LineObservation, LineStatus};
use uuid::Uuid;

#[tokio::test]
async fn prepaid_bot_receipts_survive_restart_without_replaying_daily_or_reset() {
    let SignedStore {
        store,
        mut auth,
        token,
        directories,
    } = signed_store();
    let reader = store.handle();
    let line = reader
        .observe_line(LineObservation {
            backend: "synthetic-modem".into(),
            fingerprint: Some([19; 32]),
            status: LineStatus::Ready,
        })
        .unwrap()
        .line;
    let binding = Binding::from_owner(&mut auth, token.expose()).unwrap();
    let directory = directories[2].path();
    let mut queue = Queue::open(directory, binding.clone()).unwrap();
    let id = || Uuid::new_v4().to_string();
    let target = id();
    let policy = Policy {
        enabled: true,
        targets: vec![Target {
            id: target.clone(),
            destination: Destination::Dingtalk {
                access_token: Secret::new("fixturetoken".into()),
                secret: Some(Secret::new("SECfixture".into())),
            },
        }],
        rules: vec![Rule {
            id: id(),
            targets: vec![target.clone()],
            share: Share::Notice,
            sender_equals: None,
            body_contains: None,
            line: None,
            conditions: None,
        }],
    };
    queue
        .configure_owner(&mut auth, &reader, token.expose(), 0, &id(), policy)
        .unwrap();
    for (key, event, message, reply, expected) in [
        (
            "prepaid-daily:1122334455667788:2026-06-15",
            "prepaid_activation_daily_reminder",
            "剩余天数：15 天",
            r#"{"errcode":0}"#,
            State::Confirmed,
        ),
        (
            "prepaid-daily:1122334455667788:2026-06-16",
            "prepaid_activation_daily_reminder",
            "剩余天数：14 天",
            r#"{"errcode":310000}"#,
            State::Unknown,
        ),
        (
            "prepaid-reset:1122334455667788:manual:22222222-2222-4222-8222-222222222222",
            "prepaid_activation_reset",
            "已重新计时",
            r#"{"errcode":0}"#,
            State::Confirmed,
        ),
    ] {
        let enqueue = |queue: &mut Queue| {
            queue
                .enqueue_notice(
                    &binding,
                    &id(),
                    key,
                    &target,
                    line,
                    "保号提醒",
                    message,
                    event,
                )
                .unwrap()
        };
        let original = enqueue(&mut queue);
        let claim = queue.claim_current(&auth, &reader, 1).unwrap().unwrap();
        assert_eq!(claim.id, original.id);
        let mut server =
            Server::for_host(response("200 OK", reply.as_bytes()), "oapi.dingtalk.com").await;
        let sender = HttpsSender::new(vec![server.certificate.clone()]).unwrap();
        let mut egress = route(&server);
        let (_stop, cancel) = watch::channel(false);
        let outcome = sender
            .deliver(
                &claim,
                &mut egress,
                &mut Current {
                    q: &queue,
                    auth: &auth,
                    reader: reader.clone(),
                    revoke: None,
                },
                cancel,
            )
            .await;
        server.joined().await;
        assert_eq!(egress.requested, [("oapi.dingtalk.com".to_string(), 443)]);
        let requests = server.seen.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let body: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(
            body["text"]["content"],
            format!("RustSimHub 保号提醒\n{message}")
        );
        assert_eq!(outcome.queue_state(), expected);
        outcome.validate_claim(&claim).unwrap();
        queue
            .finish_report(
                &binding,
                &claim,
                outcome.queue_state(),
                outcome.failure_reason(),
            )
            .unwrap();
        assert!(queue.confirmed_sms_id(&claim).unwrap().is_none());
        drop(queue);
        queue = Queue::open_current(directory, &auth).unwrap();
        let replay = enqueue(&mut queue);
        assert_eq!(replay.id, original.id);
        assert_eq!(replay.state, expected);
        assert!(queue.claim_current(&auth, &reader, 1).unwrap().is_none());
    }
    assert_eq!(queue.receipts(0, 32).unwrap().len(), 3);
}
