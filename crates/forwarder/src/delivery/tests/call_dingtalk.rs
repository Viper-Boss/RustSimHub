// SPDX-License-Identifier: AGPL-3.0-only
//! Exercise each opt-in separately, from modem observations to the persisted
//! receipt. Egress connects to the local TLS fixture regardless of the URL.
use super::*;
use crate::LogFilter;
use rustsimhub_domain::CallAction;
use rustsimhub_storage::{CallObservation, CallRequest, LineObservation, LineStatus, SendContext};
use uuid::Uuid;

fn queue_call(
    share: Share,
    q: &mut Queue,
    auth: &rustsimhub_auth::Auth,
    h: &rustsimhub_storage::Handle,
) -> String {
    let principal = auth.current_principal(q.binding().owner_key).unwrap();
    let line = h.line_status().unwrap().line;
    let ctx = SendContext {
        line,
        backend: "calls".into(),
        owner: ":1.20".into(),
        modem: "/org/freedesktop/ModemManager1/Modem/0".into(),
        fingerprint: [9; 32],
    };
    let observe = |source: &str, direction, state| {
        h.observe_call(
            ctx.clone(),
            CallObservation {
                source: source.into(),
                number: "+12025550129".into(),
                direction,
                state,
                reason: 0,
            },
            || true,
        )
        .unwrap()
    };
    // An unrelated completed call must not match the sole selected category.
    let other = if share == Share::OutgoingCall { 1 } else { 2 };
    observe("other", other, if other == 1 { 3 } else { 1 });
    observe("other", other, 7);
    let outgoing = share == Share::OutgoingCall;
    let direction = if outgoing { 2 } else { 1 };
    let call = observe("selected", direction, if outgoing { 1 } else { 3 });
    if share == Share::AnsweredCall {
        observe("selected", 1, 4);
    } else if share == Share::RejectedCall {
        let op = h
            .prepare_call(
                CallRequest {
                    idempotency_key: Uuid::new_v4().to_string(),
                    line,
                    action: CallAction::Hangup,
                    call_id: Some(call.id.clone()),
                    payload: String::new(),
                },
                principal.clone(),
                ctx.clone(),
                || true,
            )
            .unwrap();
        h.begin_call(op.id.clone(), principal.clone(), ctx.clone(), || true)
            .unwrap();
        h.permit_call(
            op.id.clone(),
            principal.clone(),
            ctx.clone(),
            call.id.clone(),
            ("/org/freedesktop/ModemManager1/Call/1".into(), 1),
            || true,
        )
        .unwrap();
        // The modem can report the end before the control operation returns.
        observe("selected", 1, 7);
        assert_eq!(q.capture_current(auth, h, 1).unwrap(), 0);
        h.confirm_call(op.id, principal, ctx.clone(), || true)
            .unwrap();
    } else if outgoing {
        observe("selected", 2, 2);
    }
    if share != Share::RejectedCall {
        assert_eq!(q.capture_current(auth, h, 1).unwrap(), 0);
        observe("selected", direction, 7);
    }
    observe("selected", direction, 7);
    assert_eq!(q.capture_current(auth, h, 1).unwrap(), 1);
    call.id
}

fn assert_request(server: &Server, title: &str, outgoing: bool) {
    let seen = server.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    let (stamp, sign) = seen[0]
        .line
        .strip_prefix("POST /robot/send?access_token=fixturetoken&timestamp=")
        .unwrap()
        .strip_suffix(" HTTP/1.1")
        .unwrap()
        .split_once("&sign=")
        .unwrap();
    assert_eq!(
        sign,
        crate::model::dingtalk_sign("SECfixture", stamp.parse().unwrap())
    );
    let body: serde_json::Value = serde_json::from_slice(&seen[0].body).unwrap();
    assert_eq!(body["msgtype"], "text");
    let label = if outgoing {
        "所拨号码"
    } else {
        "来电号码"
    };
    let content = body["text"]["content"].as_str().unwrap();
    let time = content
        .strip_prefix(&format!(
            "RustSimHub {title}\n{label}：+12025550129\n时间："
        ))
        .unwrap();
    time::OffsetDateTime::parse(time, &time::format_description::well_known::Rfc3339).unwrap();
}

async fn run(share: Share, event: &str, title: &str, token_denied: bool) {
    let SignedStore {
        store,
        mut auth,
        token,
        directories,
    } = signed_store();
    let h = store.handle();
    h.observe_line(LineObservation {
        backend: "calls".into(),
        fingerprint: Some([9; 32]),
        status: LineStatus::Ready,
    })
    .unwrap();
    let binding = Binding::from_owner(&mut auth, token.expose()).unwrap();

    let dir = directories[2].path();
    let mut q = Queue::open(dir, binding.clone()).unwrap();
    let id = || Uuid::new_v4().to_string();
    let target = id();
    let rule = id();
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
            id: rule.clone(),
            targets: vec![target.clone()],
            share,
            sender_equals: None,
            body_contains: None,
            line: None,
            conditions: None,
        }],
    };
    q.configure_owner(&mut auth, &h, token.expose(), 0, &id(), policy)
        .unwrap();
    let call_id = queue_call(share, &mut q, &auth, &h);
    let claim = q.claim_current(&auth, &h, 1).unwrap().unwrap();
    let reply = if token_denied {
        r#"{"errcode":400101}"#
    } else {
        r#"{"errcode":0,"errmsg":"ok"}"#
    };
    let mut server =
        Server::for_host(response("200 OK", reply.as_bytes()), "oapi.dingtalk.com").await;
    let mut connector = route(&server);
    let sender = HttpsSender::new(vec![server.certificate.clone()]).unwrap();
    let (_stop, cancel) = watch::channel(false);
    let result = sender
        .deliver(
            &claim,
            &mut connector,
            &mut Current {
                q: &q,
                auth: &auth,
                reader: h.clone(),
                revoke: None,
            },
            cancel,
        )
        .await;
    result.validate_claim(&claim).unwrap();
    if token_denied {
        assert_eq!(
            result,
            DeliveryOutcome::Unknown {
                status: Some(200),
                reason: Failure::DingtalkToken
            }
        );
    } else {
        assert_eq!(result, DeliveryOutcome::Confirmed { status: 200 });
    }
    q.finish_report(
        &binding,
        &claim,
        result.queue_state(),
        result.failure_reason(),
    )
    .unwrap();
    server.joined().await;
    assert_eq!(
        connector.requested,
        [("oapi.dingtalk.com".to_string(), 443)]
    );
    assert_request(&server, title, share == Share::OutgoingCall);
    drop(q);
    let mut q = Queue::open(dir, binding).unwrap();
    assert_eq!(q.capture_current(&auth, &h, 1).unwrap(), 0);
    assert!(q.claim_current(&auth, &h, 1).unwrap().is_none());
    let page = q
        .log_page(
            LogFilter {
                kind: Some(event.into()),
                ..Default::default()
            },
            None,
            10,
        )
        .unwrap();
    assert_eq!(page.records.len(), 1);
    let receipt = &page.records[0].receipt;
    assert_eq!(receipt.id, claim.id);
    assert_eq!(receipt.target_id, target);
    assert_eq!(receipt.rule_id, rule);
    assert_eq!(receipt.message_id, call_id);
    assert_eq!(receipt.call_kind.as_deref(), Some(event));
    assert_eq!(receipt.state, result.queue_state());
    assert_eq!(receipt.failure_reason, result.failure_reason());
    let log = serde_json::to_string(&page).unwrap();
    for private in ["12025550129", "fixturetoken", "SECfixture"] {
        assert!(!log.contains(private));
    }
}

#[tokio::test]
async fn missed() {
    run(Share::MissedCall, "missed_call", "未接来电", false).await;
}
#[tokio::test]
async fn answered() {
    run(Share::AnsweredCall, "answered_call", "已接来电", false).await;
}
#[tokio::test]
async fn rejected() {
    run(Share::RejectedCall, "rejected_call", "主动拒接", false).await;
}
#[tokio::test]
async fn outgoing() {
    run(Share::OutgoingCall, "outgoing_call", "主动呼叫", false).await;
}
#[tokio::test]
async fn http_success_with_denied_token_never_confirms_or_replays() {
    run(Share::MissedCall, "missed_call", "未接来电", true).await;
}
