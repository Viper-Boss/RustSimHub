// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use axum::{
    body::{to_bytes, Body},
    http::Request as HttpRequest,
};
use std::sync::atomic::AtomicUsize;
use tokio::net::UnixListener;
use tower::ServiceExt;

const SESSION: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
fn lease() -> CallLease {
    CallLease {
        call_id: "00000000-0000-4000-8000-000000000001".into(),
        boot: "a".repeat(64),
        line: rustsimhub_domain::LineEpoch(1),
        generation: 1,
        expires_in_seconds: 30,
    }
}
fn offer() -> String {
    "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=sendrecv\r\na=rtcp-mux\r\na=rtpmap:111 opus/48000/2\r\na=candidate:1 1 udp 100 127.0.0.1 12001 typ host\r\na=candidate:2 1 udp 100 10.20.30.40 12002 typ host\r\n".into()
}
fn request(action: serde_json::Value, token: char) -> Request {
    request_lease(action, token, Some(lease()))
}
fn request_lease(action: serde_json::Value, token: char, lease: Option<CallLease>) -> Request {
    let body=serde_json::to_vec(&serde_json::json!({"protocol":1,"id":"request","token":token.to_string().repeat(64),"lease":lease,"command":action})).unwrap();
    let mut r = super::super::tests::request("https://localhost:8443", "localhost:8443", body);
    *r.uri_mut() = "/api/media/v1".parse().unwrap();
    r.extensions_mut().insert(Connection {
        peer: "127.0.0.1".parse().unwrap(),
        local: "127.0.0.2".parse().unwrap(),
    });
    r.headers_mut()
        .insert("x-forwarded-for", HeaderValue::from_static("8.8.8.8"));
    r
}
fn command(op: &str) -> serde_json::Value {
    serde_json::json!({"op":op,"session":SESSION})
}
fn prepare() -> serde_json::Value {
    serde_json::json!({"op":"prepare","session":SESSION,"offer":offer()})
}
fn connect() -> serde_json::Value {
    serde_json::json!({"op":"connect","session":SESSION,"offer":offer()})
}
struct Fixture {
    _directory: tempfile::TempDir,
    app: App,
    phase: Arc<AtomicUsize>,
    issues: Arc<AtomicUsize>,
    worker_requests: Arc<AtomicUsize>,
    wrong_ticket: Arc<AtomicUsize>,
    core_task: tokio::task::JoinHandle<()>,
    worker_task: tokio::task::JoinHandle<()>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.core_task.abort();
        self.worker_task.abort();
    }
}
impl Fixture {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let core_path = directory.path().join("core.sock");
        let worker_path = directory.path().join("worker.sock");
        let core_listener = UnixListener::bind(&core_path).unwrap();
        let worker_listener = UnixListener::bind(&worker_path).unwrap();
        let phase = Arc::new(AtomicUsize::new(0));
        let issues = Arc::new(AtomicUsize::new(0));
        let worker_requests = Arc::new(AtomicUsize::new(0));
        let wrong_ticket = Arc::new(AtomicUsize::new(0));
        let count = issues.clone();
        let wrong = wrong_ticket.clone();
        let core_task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = core_listener.accept().await.unwrap();
                let len = stream.read_u32().await.unwrap();
                let mut bytes = vec![0; len as usize];
                stream.read_exact(&mut bytes).await.unwrap();
                let request = parse_auth_request(&bytes).unwrap();
                let result = match request.command {
                    AuthCommand::CheckMediaPreflight { token } if token.starts_with('d') => {
                        serde_json::json!({"error":"permission_denied"})
                    }
                    AuthCommand::CheckMediaPreflight { token } => {
                        serde_json::json!({"media_preflight_valid":true,"binding":if token.starts_with('b') {"f".repeat(64)}else{"e".repeat(64)}})
                    }
                    AuthCommand::CheckMediaLease { token, .. } if token.starts_with('d') => {
                        serde_json::json!({"error":"permission_denied"})
                    }
                    AuthCommand::CheckMediaLease { token, .. } => {
                        serde_json::json!({"media_lease_valid":true,"binding":if token.starts_with('b') {"b".repeat(64)}else{"a".repeat(64)}})
                    }
                    AuthCommand::IssueMedia { peer_key, .. } => {
                        assert_eq!(peer_key, [7; 32]);
                        count.fetch_add(1, Ordering::Relaxed);
                        serde_json::json!({"ticket":vec![9;32],"boot":"c".repeat(64),"peer_key":if wrong.load(Ordering::Relaxed)==0 {[7;32]}else{[8;32]}})
                    }
                    _ => panic!("unexpected synthetic core operation"),
                };
                let bytes = serde_json::to_vec(
                    &serde_json::json!({"protocol":2,"id":request.id,"result":result}),
                )
                .unwrap();
                stream.write_u32(bytes.len() as u32).await.unwrap();
                stream.write_all(&bytes).await.unwrap();
            }
        });
        let state = phase.clone();
        let requests = worker_requests.clone();
        let worker_task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = worker_listener.accept().await.unwrap();
                let len = stream.read_u32().await.unwrap();
                let mut bytes = vec![0; len as usize];
                stream.read_exact(&mut bytes).await.unwrap();
                let request = wire::parse(&bytes).unwrap();
                requests.fetch_add(1, Ordering::Relaxed);
                let session = request.command.session().to_owned();
                let mut answer = None;
                let result = match request.command {
                    Command::Prepare {
                        peer_ip,
                        bind_ip,
                        offer,
                        ..
                    } => {
                        assert_eq!(peer_ip, "127.0.0.1".parse::<IpAddr>().unwrap());
                        assert_eq!(bind_ip, Some("127.0.0.2".parse().unwrap()));
                        assert!(!offer.contains("10.20.30.40"));
                        answer = Some("synthetic_answer".into());
                        None
                    }
                    Command::Inspect { .. } if state.load(Ordering::Relaxed) == 4 => {
                        Some(wire::Failure::Closed)
                    }
                    Command::Inspect { .. } => None,
                    Command::Authorize { credentials, .. } => {
                        assert_eq!(credentials.peer_key, [7; 32]);
                        assert_eq!(credentials.ticket, [9; 32]);
                        state.store(2, Ordering::Relaxed);
                        None
                    }
                    Command::Stop { .. } | Command::StopAll { .. } => {
                        state.store(3, Ordering::Relaxed);
                        None
                    }
                };
                let current = state.load(Ordering::Relaxed);
                let phase = match current {
                    0 => Phase::Handshaking,
                    1 => Phase::Verified,
                    2 => Phase::Active,
                    _ => Phase::Closed,
                };
                let result = match result {
                    Some(e) => Err(e),
                    None => Ok(Snapshot {
                        session,
                        phase,
                        peer_key: (current >= 1).then_some([7; 32]),
                        answer,
                        pcm_opened: current == 2,
                        failure: None,
                        counters: wire::Counters::default(),
                    }),
                };
                let bytes = serde_json::to_vec(&wire::Reply {
                    protocol: 1,
                    id: request.id,
                    result,
                })
                .unwrap();
                stream.write_u32(bytes.len() as u32).await.unwrap();
                stream.write_all(&bytes).await.unwrap();
            }
        });
        let mut app = super::super::tests::app(core_path);
        let uid = std::fs::metadata(directory.path()).unwrap().uid();
        app.media = Some(Arc::new(Bridge::with_uid(worker_path, uid)));
        Self {
            _directory: directory,
            app,
            phase,
            issues,
            worker_requests,
            wrong_ticket,
            core_task,
            worker_task,
        }
    }
    async fn send(&self, r: Request) -> Response {
        router(self.app.clone()).oneshot(r).await.unwrap()
    }
}
#[tokio::test]
async fn invalid_media_id_is_rejected_before_authorization() {
    let f = Fixture::new().await;
    for id in [" ", "a\nb", &"a".repeat(129)] {
        let mut r = request(command("poll"), 'a');
        *r.body_mut() = Body::from(
            serde_json::to_vec(&serde_json::json!({
                "protocol":1, "id":id, "token":"a".repeat(64), "command":command("poll")
            }))
            .unwrap(),
        );
        assert_eq!(f.send(r).await.status(), StatusCode::BAD_REQUEST);
    }
    assert_eq!(f.worker_requests.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn brief_background_inspection_does_not_reject_poll_or_skip_authority() {
    let f = Fixture::new().await;
    assert_eq!(
        f.send(request(prepare(), 'a')).await.status(),
        StatusCode::OK
    );
    f.phase.store(2, Ordering::Relaxed);
    let bridge = f.app.media.as_ref().unwrap().clone();
    for token in ['a', 'b'] {
        let guard = bridge.slot.lock().await;
        let release = async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(guard);
        };
        let (response, ()) = tokio::join!(f.send(request(command("poll"), token)), release);
        assert_eq!(
            response.status(),
            if token == 'a' {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            }
        );
    }
    let before = f.worker_requests.load(Ordering::Relaxed);
    let _guard = bridge.slot.lock().await;
    assert_eq!(
        f.send(request(command("poll"), 'a')).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(f.worker_requests.load(Ordering::Relaxed), before);
    assert_eq!(f.issues.load(Ordering::Relaxed), 0);
}
#[tokio::test]
async fn observed_peer_owner_and_real_verified_phase_precede_single_ticket() {
    let f = Fixture::new().await;
    assert_eq!(
        f.send(request(prepare(), 'd')).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(f.worker_requests.load(Ordering::Relaxed), 0);
    let response = f.send(request(prepare(), 'a')).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 32768).await.unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    assert!(text.contains("synthetic_answer"));
    assert!(!text.contains("peer_key") && !text.contains("ticket") && !text.contains("binding"));
    assert_eq!(
        f.send(request(prepare(), 'a')).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        f.send(request(command("activate"), 'a')).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(f.issues.load(Ordering::Relaxed), 0);
    let internal_check =
        serde_json::json!({"op":"check_media_lease","token":"a".repeat(64),"lease":lease()});
    let body = serde_json::to_vec(
        &serde_json::json!({"protocol":2,"id":"request","command":internal_check}),
    )
    .unwrap();
    let r = super::super::tests::request("https://localhost:8443", "localhost:8443", body);
    assert_eq!(f.send(r).await.status(), StatusCode::FORBIDDEN);
    let before = f.worker_requests.load(Ordering::Relaxed);
    assert_eq!(
        f.send(request(command("stop"), 'b')).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(f.worker_requests.load(Ordering::Relaxed), before);
    f.phase.store(1, Ordering::Relaxed);
    let response = f.send(request(command("activate"), 'a')).await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 32768).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["result"]["phase"], "active");
    assert!(value["result"].get("peer_key").is_none());
    assert_eq!(f.issues.load(Ordering::Relaxed), 1);
    assert_eq!(
        f.send(request(command("activate"), 'a')).await.status(),
        StatusCode::OK
    );
    assert_eq!(f.issues.load(Ordering::Relaxed), 1);
    assert_eq!(
        f.send(request(command("stop"), 'a')).await.status(),
        StatusCode::OK
    );
    f.app.media.as_ref().unwrap().reap().await;
    assert!(f.app.media.as_ref().unwrap().slot.lock().await.is_none());
}
#[tokio::test]
async fn injection_cross_origin_missing_connection_and_changed_offer_fail_closed() {
    let f = Fixture::new().await;
    for action in [
        serde_json::json!({"op":"stop_all","session":SESSION}),
        serde_json::json!({"op":"activate","session":SESSION,"peer_key":vec![7;32]}),
        serde_json::json!({"op":"prepare","session":SESSION,"offer":offer(),"bind_ip":"127.0.0.2"}),
    ] {
        assert_eq!(
            f.send(request(action, 'a')).await.status(),
            StatusCode::BAD_REQUEST
        );
    }
    let mut r = request(prepare(), 'a');
    r.extensions_mut().remove::<Connection>();
    assert_eq!(f.send(r).await.status(), StatusCode::FORBIDDEN);
    let mut r = request(prepare(), 'a');
    r.headers_mut().insert(
        header::ORIGIN,
        HeaderValue::from_static("https://evil.invalid"),
    );
    assert_eq!(f.send(r).await.status(), StatusCode::FORBIDDEN);
    let mut r = request(prepare(), 'a');
    r.extensions_mut().insert(Connection {
        peer: "8.8.8.8".parse().unwrap(),
        local: "127.0.0.2".parse().unwrap(),
    });
    assert_eq!(f.send(r).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(f.worker_requests.load(Ordering::Relaxed), 0);
    assert_eq!(
        f.send(request(prepare(), 'a')).await.status(),
        StatusCode::OK
    );
    let changed = serde_json::json!({"op":"prepare","session":SESSION,"offer":offer()+"a=x-test:changed\r\n"});
    assert_eq!(
        f.send(request(changed, 'a')).await.status(),
        StatusCode::CONFLICT
    );
    let mut r = request(command("poll"), 'a');
    r.extensions_mut().insert(Connection {
        peer: "127.0.0.2".parse().unwrap(),
        local: "127.0.0.2".parse().unwrap(),
    });
    assert_eq!(f.send(r).await.status(), StatusCode::FORBIDDEN);
}
#[tokio::test]
async fn ambiguous_activation_and_substituted_core_grant_stop_without_reissue() {
    for ambiguous in [true, false] {
        let f = Fixture::new().await;
        assert_eq!(
            f.send(request(prepare(), 'a')).await.status(),
            StatusCode::OK
        );
        f.phase.store(1, Ordering::Relaxed);
        if ambiguous {
            f.app
                .media
                .as_ref()
                .unwrap()
                .slot
                .lock()
                .await
                .as_mut()
                .unwrap()
                .activation_started = true;
        } else {
            f.wrong_ticket.store(1, Ordering::Relaxed);
        }
        assert_eq!(
            f.send(request(command("activate"), 'a')).await.status(),
            if ambiguous {
                StatusCode::CONFLICT
            } else {
                StatusCode::FORBIDDEN
            }
        );
        assert_eq!(f.phase.load(Ordering::Relaxed), 3);
        assert_eq!(f.issues.load(Ordering::Relaxed), usize::from(!ambiguous));
        assert_eq!(
            f.send(request(command("activate"), 'a')).await.status(),
            StatusCode::OK
        );
        assert_eq!(f.issues.load(Ordering::Relaxed), usize::from(!ambiguous));
    }
}
#[tokio::test]
async fn edge_takeover_and_reaper_clear_only_acknowledged_owned_resources() {
    let f = Fixture::new().await;
    assert_eq!(
        f.send(request(prepare(), 'a')).await.status(),
        StatusCode::OK
    );
    f.phase.store(4, Ordering::Relaxed);
    f.app.media.as_ref().unwrap().reap().await;
    assert!(f.app.media.as_ref().unwrap().slot.lock().await.is_none());
    f.phase.store(0, Ordering::Relaxed);
    assert_eq!(
        f.send(request(prepare(), 'a')).await.status(),
        StatusCode::OK
    );
    f.phase.store(2, Ordering::Relaxed);
    f.app.media.as_ref().unwrap().takeover().await.unwrap();
    assert_eq!(f.phase.load(Ordering::Relaxed), 3);
    assert!(f.app.media.as_ref().unwrap().slot.lock().await.is_none());
    assert_eq!(f.issues.load(Ordering::Relaxed), 0);
}
#[tokio::test]
async fn generic_http_cannot_issue_media_and_disabled_mode_keeps_microphone_off() {
    let f = Fixture::new().await;
    let body=serde_json::to_vec(&serde_json::json!({"protocol":2,"id":"request","command":{"op":"issue_media","token":"a".repeat(64),"lease":lease(),"peer_key":vec![7;32]}})).unwrap();
    let r = super::super::tests::request("https://localhost:8443", "localhost:8443", body);
    assert_eq!(f.send(r).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(f.issues.load(Ordering::Relaxed), 0);
    let body=serde_json::to_vec(&serde_json::json!({"protocol":2,"id":"request","command":{"op":"check_media_preflight","token":"a".repeat(64)}})).unwrap();
    assert_eq!(
        f.send(super::super::tests::request(
            "https://localhost:8443",
            "localhost:8443",
            body
        ))
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let mut app = f.app.clone();
    app.media = None;
    let response = router(app).oneshot(request(prepare(), 'a')).await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.headers()["permissions-policy"],
        "camera=(), microphone=(), geolocation=()"
    );
    let response = f
        .send(
            HttpRequest::builder()
                .uri("/api/media/capabilities")
                .header(header::HOST, "localhost:8443")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["permissions-policy"],
        "camera=(), microphone=(self), geolocation=()"
    );
}
#[tokio::test]
async fn preconnection_has_no_ticket_and_promotes_once_to_exact_call_authority() {
    let f = Fixture::new().await;
    assert_eq!(
        f.send(request_lease(connect(), 'd', None)).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(f.worker_requests.load(Ordering::Relaxed), 0);
    assert_eq!(
        f.send(request_lease(connect(), 'a', None)).await.status(),
        StatusCode::OK
    );
    assert_eq!(f.issues.load(Ordering::Relaxed), 0);
    assert_eq!(
        f.send(request_lease(command("poll"), 'b', None))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        f.send(request_lease(command("activate"), 'a', None))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        f.send(request(command("activate"), 'a')).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(f.issues.load(Ordering::Relaxed), 0);
    f.phase.store(1, Ordering::Relaxed);
    assert_eq!(
        f.send(request_lease(command("poll"), 'a', None))
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        f.send(request(command("activate"), 'b')).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        f.send(request(command("activate"), 'a')).await.status(),
        StatusCode::OK
    );
    assert_eq!(f.issues.load(Ordering::Relaxed), 1);
    assert_eq!(
        f.send(request(command("activate"), 'a')).await.status(),
        StatusCode::OK
    );
    assert_eq!(f.issues.load(Ordering::Relaxed), 1);
    assert_eq!(
        f.send(request_lease(command("poll"), 'a', None))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        f.send(request(command("poll"), 'b')).await.status(),
        StatusCode::FORBIDDEN
    );
    let slot = f.app.media.as_ref().unwrap().slot.lock().await;
    assert!(slot.as_ref().unwrap().preflight_until.is_none());
    assert_eq!(slot.as_ref().unwrap().binding, "a".repeat(64));
}
#[tokio::test]
async fn an_answered_call_replaces_an_unused_preconnection_but_nothing_else() {
    let other = "b".repeat(32);
    let answer = |token, lease| {
        request_lease(
            serde_json::json!({"op":"prepare","session":other,"offer":offer()}),
            token,
            lease,
        )
    };
    let f = Fixture::new().await;
    let bridge = f.app.media.as_ref().unwrap();
    let held = || async { bridge.slot.lock().await.as_ref().map(|s| s.session.clone()) };
    f.send(request_lease(connect(), 'a', None)).await;
    // Neither a missing nor a refused lease may take the connection away.
    assert_eq!(
        f.send(answer('b', None)).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        f.send(answer('d', Some(lease()))).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(held().await.as_deref(), Some(SESSION));
    assert_eq!(f.phase.load(Ordering::Relaxed), 0);
    // The same connection cannot turn into another kind of session.
    assert_eq!(
        f.send(request(prepare(), 'a')).await.status(),
        StatusCode::BAD_REQUEST
    );
    let before = f.worker_requests.load(Ordering::Relaxed);
    assert_eq!(
        f.send(answer('b', Some(lease()))).await.status(),
        StatusCode::OK
    );
    // Stopped, seen closed, then prepared: in that order.
    assert_eq!(f.worker_requests.load(Ordering::Relaxed), before + 3);
    assert_eq!(held().await, Some(other.clone()));
    assert!(bridge
        .slot
        .lock()
        .await
        .as_ref()
        .unwrap()
        .preflight_until
        .is_none());
    assert_eq!(f.issues.load(Ordering::Relaxed), 0);
    assert_eq!(
        f.send(request_lease(command("poll"), 'a', None))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    // A session that belongs to a call is never replaced.
    let f = Fixture::new().await;
    let bridge = f.app.media.as_ref().unwrap();
    f.send(request(prepare(), 'a')).await;
    assert_eq!(
        f.send(answer('b', Some(lease()))).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(bridge.slot.lock().await.as_ref().unwrap().session, SESSION);
    assert_eq!(f.phase.load(Ordering::Relaxed), 0);
}
#[tokio::test]
async fn pending_timeout_is_absolute_and_closes_transport_without_a_ticket() {
    let f = Fixture::new().await;
    assert_eq!(
        f.send(request_lease(connect(), 'a', None)).await.status(),
        StatusCode::OK
    );
    let bridge = f.app.media.as_ref().unwrap();
    let original = bridge.slot.lock().await.as_ref().unwrap().preflight_until;
    assert_eq!(
        f.send(request_lease(command("poll"), 'a', None))
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        bridge.slot.lock().await.as_ref().unwrap().preflight_until,
        original
    );
    bridge.slot.lock().await.as_mut().unwrap().preflight_until =
        Some(Instant::now() - Duration::from_secs(1));
    bridge.reap().await;
    assert!(bridge.slot.lock().await.is_none());
    assert_eq!(f.phase.load(Ordering::Relaxed), 3);
    assert_eq!(f.issues.load(Ordering::Relaxed), 0);
}
#[tokio::test]
async fn an_offer_without_the_peers_address_goes_on_bare_and_only_after_authorization() {
    let f = Fixture::new().await;
    let no_match = serde_json::json!({
        "op":"connect", "session":SESSION, "offer":offer().replace("127.0.0.1", "192.0.2.77")
    });
    let bad_sdp = serde_json::json!({"op":"connect", "session":SESSION, "offer":"\0"});
    for (action, token, status, code) in [
        (
            no_match.clone(),
            'd',
            StatusCode::FORBIDDEN,
            "request_denied",
        ),
        (bad_sdp, 'a', StatusCode::BAD_REQUEST, "request_denied"),
    ] {
        let response = f.send(request_lease(action, token, None)).await;
        assert_eq!(response.status(), status);
        let body = to_bytes(response.into_body(), 128).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({"error":code})
        );
    }
    assert!(f.app.media.as_ref().unwrap().slot.lock().await.is_none());
    assert_eq!(f.worker_requests.load(Ordering::Relaxed), 0);
    // The fixture worker checks that it is still told the real peer.
    let sent = f.send(request_lease(no_match, 'a', None)).await;
    assert_eq!(result(sent).await["peer_unnamed"], true);
    let named = Fixture::new().await;
    let sent = named.send(request_lease(connect(), 'a', None)).await;
    assert!(result(sent).await.get("peer_unnamed").is_none());
}
async fn result(response: Response) -> serde_json::Value {
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 4096).await.unwrap();
    serde_json::from_slice::<serde_json::Value>(&body).unwrap()["result"].clone()
}

/// The registered relay's worker: one connection at a time, like the real one.
struct Relayed {
    fixture: Fixture,
    log: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Relayed {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Relayed {
    async fn new() -> Self {
        let fixture = Fixture::new().await;
        let path = fixture._directory.path().join("remote.sock");
        let listener = UnixListener::bind(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o660)).unwrap();
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        let task = tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut phase = Phase::Handshaking;
                while let Ok(length) = stream.read_u32().await {
                    let mut bytes = vec![0; length as usize];
                    stream.read_exact(&mut bytes).await.unwrap();
                    let request = relay::parse(&bytes).unwrap();
                    let session = request.command.session().to_owned();
                    let (mut answer, mut access) = (None, None);
                    let name = match request.command {
                        relay::Command::Access { relay_handle, .. } => {
                            assert_eq!(relay_handle, "primary");
                            phase = Phase::Closed;
                            access = Some(relay::Access {
                                host: "relay.example.org".into(),
                                port: 5349,
                                username: "1800003600:rsh".into(),
                                credential: "synthetic".into(),
                                expires_in_seconds: 3600,
                            });
                            "access"
                        }
                        relay::Command::Prepare {
                            expected_peer,
                            offer,
                            ..
                        } => {
                            assert_eq!(expected_peer, [7; 32]);
                            assert_eq!(offer.matches("a=candidate:").count(), 1);
                            answer = Some("relayed_answer".into());
                            "prepare"
                        }
                        relay::Command::Inspect { .. } => {
                            if phase == Phase::Handshaking {
                                phase = Phase::Verified;
                            }
                            "inspect"
                        }
                        relay::Command::Authorize { credentials, .. } => {
                            assert_eq!(credentials.peer_key, [7; 32]);
                            phase = Phase::Active;
                            "authorize"
                        }
                        relay::Command::Stop { .. } => {
                            phase = Phase::Closing;
                            "stop"
                        }
                    };
                    seen.lock()
                        .unwrap()
                        .push(format!("{name} {}", &session[..1]));
                    let last = matches!(phase, Phase::Closed | Phase::Closing);
                    let verified = matches!(phase, Phase::Verified | Phase::Active);
                    let reply = serde_json::to_vec(&relay::Reply {
                        protocol: relay::PROTOCOL,
                        id: request.id,
                        result: Ok(relay::Snapshot {
                            session,
                            phase,
                            peer_key: verified.then_some([7; 32]),
                            answer,
                            pcm_opened: phase == Phase::Active,
                            counters: Default::default(),
                            failure: None,
                            release: relay::Release::Unknown,
                            access,
                        }),
                    })
                    .unwrap();
                    stream.write_u32(reply.len() as u32).await.unwrap();
                    stream.write_all(&reply).await.unwrap();
                    if last {
                        break;
                    }
                }
                seen.lock().unwrap().push("closed".into());
            }
        });
        Self { fixture, log, task }
    }
    async fn send(&self, action: serde_json::Value, token: char, controls: bool) -> Response {
        self.fixture
            .send(request_lease(action, token, controls.then(lease)))
            .await
    }
    fn log(&self) -> Vec<String> {
        std::mem::take(&mut *self.log.lock().unwrap())
    }
    async fn slot(&self) -> Option<String> {
        let bridge = self.fixture.app.media.as_ref().unwrap();
        let slot = bridge.slot.lock().await;
        slot.as_ref().map(|s| s.session.clone())
    }
}
fn relayed_offer() -> String {
    let key = ["07"; 32].join(":");
    "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=sendrecv\r\na=rtcp-mux\r\na=rtpmap:111 opus/48000/2\r\na=fingerprint:sha-256 KEY\r\na=candidate:1 1 udp 100 9.9.9.9 50001 typ relay raddr 0.0.0.0 rport 0\r\na=candidate:2 1 udp 100 192.168.1.9 50002 typ host\r\n".replace("KEY", &key)
}
fn via_relay(op: &str, session: &str) -> serde_json::Value {
    serde_json::json!({"op":op,"session":session,"offer":relayed_offer(),"relay":true})
}

#[tokio::test]
async fn a_relayed_session_passes_every_check_of_a_local_one() {
    let f = Relayed::new().await;
    let access = serde_json::json!({"op":"relay","session":"c".repeat(32)});
    // No login for the relay without Core's word, with or without a call.
    for controls in [false, true] {
        let refused = f.send(access.clone(), 'd', controls).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert!(f.log().is_empty());
        let granted = result(f.send(access.clone(), 'a', controls).await).await;
        assert_eq!(
            granted["relay"],
            serde_json::json!({"url":"turns:relay.example.org:5349?transport=tcp","username":"1800003600:rsh","credential":"synthetic","expires_in_seconds":3600})
        );
        assert_eq!(f.slot().await, None);
        // The worker notices a little later that this connection is over.
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(f.log(), ["access c", "closed"]);
    }
    assert_eq!(
        f.send(via_relay("prepare", SESSION), 'd', true)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(f.log().is_empty());
    let prepared = result(f.send(via_relay("prepare", SESSION), 'a', true).await).await;
    assert_eq!(prepared["answer"], "relayed_answer");
    // Neither the peer key nor anything of the relay's own protocol gets out.
    assert!(prepared.get("peer_key").is_none() && prepared.get("access").is_none());
    let early = f.fixture.issues.load(Ordering::Relaxed);
    assert_eq!(early, 0);
    for (token, op) in [
        ('b', "poll"),
        ('b', "activate"),
        ('b', "stop"),
        ('d', "activate"),
    ] {
        assert_eq!(
            f.send(command(op), token, true).await.status(),
            StatusCode::FORBIDDEN
        );
    }
    // The other caller's access and session wait outside, too.
    assert_eq!(
        f.send(access.clone(), 'b', true).await.status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        result(f.send(command("poll"), 'a', true).await).await["phase"],
        "verified"
    );
    let active = result(f.send(command("activate"), 'a', true).await).await;
    assert_eq!(active["phase"], "active");
    assert_eq!(f.fixture.issues.load(Ordering::Relaxed), 1);
    assert_eq!(
        f.log(),
        ["prepare a", "inspect a", "inspect a", "authorize a"]
    );
    // Not one word of it went to the local worker.
    assert_eq!(f.fixture.worker_requests.load(Ordering::Relaxed), 0);
    result(f.send(command("stop"), 'a', true).await).await;
    f.fixture.app.media.as_ref().unwrap().reap().await;
    assert_eq!(f.slot().await, None);
}
#[tokio::test]
async fn a_relayed_offer_needs_exactly_one_relayed_address_and_one_certificate() {
    let f = Relayed::new().await;
    let second = relayed_offer() + "a=candidate:3 1 udp 9 9.9.9.9 50003 typ relay\r\n";
    let key = format!("a=fingerprint:sha-256 {}\r\n", ["08"; 32].join(":"));
    for (offer, code) in [
        (offer(), "request_denied"),
        (
            relayed_offer().replace("typ relay", "typ srflx"),
            "media_no_relay_candidate",
        ),
        (second, "media_no_relay_candidate"),
        (relayed_offer() + &key, "request_denied"),
        (
            relayed_offer().replace("sha-256", "sha-1"),
            "request_denied",
        ),
        (relayed_offer().replace("07:07", "07:7"), "request_denied"),
    ] {
        let sent = f
            .send(
                serde_json::json!({"op":"prepare","session":SESSION,"offer":offer,"relay":true}),
                'a',
                true,
            )
            .await;
        assert_eq!(sent.status(), StatusCode::BAD_REQUEST);
        let body = to_bytes(sent.into_body(), 128).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["error"],
            code
        );
    }
    assert!(f.log().is_empty());
    assert_eq!(f.slot().await, None);
}
#[tokio::test]
async fn without_a_registered_relay_nothing_remote_is_offered_or_reached() {
    let f = Fixture::new().await;
    let access = serde_json::json!({"op":"relay","session":SESSION});
    for action in [access, via_relay("prepare", SESSION)] {
        assert_eq!(
            f.send(request(action, 'a')).await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    assert_eq!(f.worker_requests.load(Ordering::Relaxed), 0);
    let relayed = Relayed::new().await;
    for (app, expected) in [(f.app.clone(), false), (relayed.fixture.app.clone(), true)] {
        let body = to_bytes(capabilities(State(app)).await.into_body(), 256)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["remote_relay"], expected);
    }
}
#[tokio::test]
async fn after_a_network_change_only_the_same_control_replaces_its_own_session() {
    let next = "b".repeat(32);
    for (before_relay, after_relay) in [(true, true), (true, false), (false, true), (false, false)]
    {
        let f = Relayed::new().await;
        let first = if before_relay {
            via_relay("prepare", SESSION)
        } else {
            prepare()
        };
        result(f.send(first, 'a', true).await).await;
        let again = if after_relay {
            via_relay("prepare", &next)
        } else {
            serde_json::json!({"op":"prepare","session":next,"offer":offer()})
        };
        // Someone else, someone refused, or this caller without the call.
        for (token, controls, status) in [
            ('b', true, StatusCode::CONFLICT),
            ('d', true, StatusCode::FORBIDDEN),
            ('a', false, StatusCode::BAD_REQUEST),
        ] {
            assert_eq!(
                f.send(again.clone(), token, controls).await.status(),
                status
            );
            assert_eq!(f.slot().await.as_deref(), Some(SESSION));
        }
        result(f.send(again, 'a', true).await).await;
        assert_eq!(f.slot().await, Some(next.clone()));
        assert_eq!(f.fixture.issues.load(Ordering::Relaxed), 0);
        if before_relay {
            // Gone before the next one began: they share one sound device.
            let log = f.log();
            assert_eq!(log[..3], ["prepare a", "stop a", "closed"]);
        }
    }
}
#[tokio::test]
async fn a_stopped_direct_attempt_makes_way_for_the_relay_at_once() {
    let f = Relayed::new().await;
    let next = "b".repeat(32);
    result(f.send(connect(), 'a', false).await).await;
    // Still held: without a call nobody has a claim to it.
    let relayed = via_relay("connect", &next);
    assert_eq!(
        f.send(relayed.clone(), 'a', false).await.status(),
        StatusCode::CONFLICT
    );
    result(f.send(command("stop"), 'a', false).await).await;
    result(f.send(relayed, 'a', false).await).await;
    assert_eq!(f.slot().await, Some(next));
}
#[tokio::test]
async fn a_lost_relay_connection_frees_the_slot_and_shutdown_ends_it() {
    let f = Relayed::new().await;
    let bridge = f.fixture.app.media.as_ref().unwrap();
    result(f.send(via_relay("prepare", SESSION), 'a', true).await).await;
    bridge.reap().await;
    assert_eq!(f.slot().await.as_deref(), Some(SESSION));
    f.task.abort();
    tokio::time::sleep(Duration::from_millis(20)).await;
    bridge.reap().await;
    assert_eq!(f.slot().await, None);
    let f = Relayed::new().await;
    result(f.send(via_relay("prepare", SESSION), 'a', true).await).await;
    f.fixture.phase.store(3, Ordering::Relaxed);
    let _ = f.fixture.app.media.as_ref().unwrap().takeover().await;
    assert_eq!(f.slot().await, None);
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(f.log().last().map(String::as_str), Some("closed"));
}

#[tokio::test]
async fn only_an_exact_owned_preconnection_can_confirm_expiration() {
    let f = Fixture::new().await;
    assert_eq!(
        f.send(request_lease(connect(), 'a', None)).await.status(),
        StatusCode::OK
    );
    let bridge = f.app.media.as_ref().unwrap();
    bridge.slot.lock().await.as_mut().unwrap().preflight_until =
        Some(Instant::now() - Duration::from_secs(1));
    let wrong_owner = f.send(request_lease(command("poll"), 'b', None)).await;
    assert_eq!(wrong_owner.status(), StatusCode::FORBIDDEN);
    let expired = f.send(request_lease(command("poll"), 'a', None)).await;
    assert_eq!(expired.status(), StatusCode::GONE);
    let gone = to_bytes(expired.into_body(), 128).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&gone).unwrap(),
        serde_json::json!({"error":"media_preflight_expired"})
    );
    let absent = f.send(request_lease(command("poll"), 'a', None)).await;
    assert_eq!(absent.status(), StatusCode::BAD_REQUEST);
    let absent_body = to_bytes(absent.into_body(), 128).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&absent_body).unwrap(),
        serde_json::json!({"error":"request_denied"})
    );
    assert_eq!(f.issues.load(Ordering::Relaxed), 0);
}

#[test]
fn candidate_filter_never_resolves_dns_or_accepts_other_destinations() {
    let peer = "127.0.0.1".parse().unwrap();
    let filtered = offer_for_peer(&offer(), peer).unwrap();
    assert!(filtered.0.contains("127.0.0.1") && filtered.1);
    assert!(!filtered.0.contains("10.20.30.40"));
    let mdns = offer_for_peer(&offer().replace("127.0.0.1", "client.local"), peer).unwrap();
    assert!(mdns.0.contains("127.0.0.1") && mdns.1);
    assert!(!mdns.0.contains("client.local"));
    for candidate in ["evil.example", "8.8.8.8", "::1"] {
        // Passed on without any address: the worker then only listens to the peer.
        let (offer, named) =
            offer_for_peer(&offer().replace("127.0.0.1", candidate), peer).unwrap();
        assert!(!named && !offer.contains("a=candidate:"));
    }
    assert!(offer_for_peer(&(offer() + &"a=long\r\n".repeat(161)), peer).is_err());
}

#[tokio::test]
async fn media_api_rejects_non_local_peer_before_json_parse_and_rejects_malformed_payloads() {
    let f = Fixture::new().await;
    let mut non_local = request(command("poll"), 'a');
    non_local.extensions_mut().insert(Connection {
        peer: "8.8.8.8".parse().unwrap(),
        local: "127.0.0.2".parse().unwrap(),
    });
    *non_local.body_mut() = Body::from(vec![0xff, 0xfe]);
    assert_eq!(f.send(non_local).await.status(), StatusCode::FORBIDDEN);

    for bad in [
        Vec::new(),
        vec![0xff, 0xfe],
        br#"{"protocol":1,"id":"req","token":"a","command":{"op":"poll","session":"s"},"extra":1}"#
            .to_vec(),
    ] {
        let mut req = request(command("poll"), 'a');
        *req.body_mut() = Body::from(bad);
        assert_eq!(f.send(req).await.status(), StatusCode::BAD_REQUEST);
    }
    assert_eq!(f.worker_requests.load(Ordering::Relaxed), 0);
}
