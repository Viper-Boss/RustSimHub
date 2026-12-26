// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
mod a3_nas;
use axum::body::Body;
use rustsimhub_wire::LEGACY_QUERY_MAX_BYTES;
use tokio::net::UnixListener;
use tower::ServiceExt;
pub(super) fn app(path: PathBuf) -> App {
    let uid = std::fs::metadata(path.parent().unwrap()).unwrap().uid();
    App {
        media: None,
        nas_bluetooth: false,
        updates: None,
        origins: Arc::from([(
            Box::<str>::from("https://localhost:8443"),
            Box::<str>::from("localhost:8443"),
        )]),
        socket: Arc::new(path),
        uid,
        legacy_compat: false,
        legacy_limit: Arc::new(Semaphore::new(2)),
        legacy_rate: Arc::new(Mutex::new(Rate {
            since: Instant::now(),
            remaining: 120,
        })),
        limit: Arc::new(Semaphore::new(8)),
        rate: Arc::new(Mutex::new(ApiRate::new())),
    }
}
pub(super) fn request(origin: &str, host: &str, body: Vec<u8>) -> Request {
    Request::builder()
        .method("POST")
        .uri("/api/v2")
        .header(header::HOST, host)
        .header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-rustsimhub-request", "2")
        .body(Body::from(body))
        .unwrap()
}
#[tokio::test]
async fn console_stylesheet_is_served_with_the_existing_host_and_cache_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let a = app(dir.path().join("absent.sock"));
    for (host, status) in [
        ("localhost:8443", StatusCode::OK),
        ("invalid.example", StatusCode::FORBIDDEN),
    ] {
        let req = Request::builder()
            .uri("/console.css")
            .header(header::HOST, host)
            .body(Body::empty())
            .unwrap();
        let response = router(a.clone()).oneshot(req).await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["cache-control"], "no-store");
        if status == StatusCode::OK {
            assert_eq!(
                response.headers()[header::CONTENT_TYPE],
                "text/css; charset=utf-8"
            );
            let expected = include_bytes!("../web/console.css");
            let bytes = axum::body::to_bytes(response.into_body(), expected.len())
                .await
                .unwrap();
            assert_eq!(&bytes[..], expected.as_slice());
        }
    }
}
#[tokio::test]
async fn sms_assets_are_served_with_the_existing_host_and_cache_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let a = app(dir.path().join("absent.sock"));
    for (path, expected) in [
        (
            "/forwarding.js",
            include_bytes!("../web/forwarding.js").as_slice(),
        ),
        (
            "/event-sync.js",
            include_bytes!("../web/event-sync.js").as_slice(),
        ),
        (
            "/sms-management.js",
            include_bytes!("../web/sms-management.js").as_slice(),
        ),
        (
            "/clients.js",
            include_bytes!("../web/clients.js").as_slice(),
        ),
        (
            "/console.js",
            include_bytes!("../web/console.js").as_slice(),
        ),
    ] {
        for (host, status) in [
            ("localhost:8443", StatusCode::OK),
            ("invalid.example", StatusCode::FORBIDDEN),
        ] {
            let req = Request::builder()
                .uri(path)
                .header(header::HOST, host)
                .body(Body::empty())
                .unwrap();
            let response = router(a.clone()).oneshot(req).await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()["cache-control"], "no-store");
            if status == StatusCode::OK {
                assert_eq!(
                    response.headers()[header::CONTENT_TYPE],
                    "text/javascript; charset=utf-8"
                );
                let bytes = axum::body::to_bytes(response.into_body(), expected.len())
                    .await
                    .unwrap();
                assert_eq!(&bytes[..], expected);
            }
        }
    }
}
#[tokio::test]
async fn host_origin_content_marker_size_and_role_fail_before_core() {
    let dir = tempfile::tempdir().unwrap();
    let a = app(dir.path().join("absent.sock"));
    let body = br#"{"protocol":2,"id":"a","command":{"op":"identity"}}"#.to_vec();
    for (origin, host) in [
        ("https://evil.invalid", "localhost:8443"),
        ("null", "localhost:8443"),
        ("https://localhost:8443", "evil.invalid"),
    ] {
        let response = router(a.clone())
            .oneshot(request(origin, host, body.clone()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(response.headers()["cache-control"], "no-store");
    }
    let mut missing = request("https://localhost:8443", "localhost:8443", body.clone());
    missing.headers_mut().remove("x-rustsimhub-request");
    assert_eq!(
        router(a.clone()).oneshot(missing).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let mut duplicate = request("https://localhost:8443", "localhost:8443", body.clone());
    duplicate.headers_mut().append(
        header::ORIGIN,
        HeaderValue::from_static("https://localhost:8443"),
    );
    assert_eq!(
        router(a.clone()).oneshot(duplicate).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let mut query = request("https://localhost:8443", "localhost:8443", body);
    *query.uri_mut() = "/api/v2?token=forbidden".parse().unwrap();
    assert_eq!(
        router(a.clone()).oneshot(query).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let injection =
        br#"{"protocol":2,"id":"a","command":{"op":"identity","role":"owner"}}"#.to_vec();
    assert_eq!(
        router(a.clone())
            .oneshot(request(
                "https://localhost:8443",
                "localhost:8443",
                injection
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        router(a)
            .oneshot(request(
                "https://localhost:8443",
                "localhost:8443",
                vec![b'x'; MAX_FRAME + 1]
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
}
#[tokio::test]
async fn network_tests_keep_the_same_origin_marker_and_query_fences() {
    let d = tempfile::tempdir().unwrap();
    let a = app(d.path().join("absent.sock"));
    for (origin, marker, path) in [
        ("https://evil.invalid", true, "/api/network/v1/test"),
        ("https://localhost:8443", false, "/api/network/v1/test"),
        (
            "https://localhost:8443",
            true,
            "/api/network/v1/test?token=bad",
        ),
    ] {
        let mut r = request(origin, "localhost:8443", br#"{}"#.to_vec());
        *r.uri_mut() = path.parse().unwrap();
        if !marker {
            r.headers_mut().remove("x-rustsimhub-request");
        }
        assert_eq!(
            router(a.clone()).oneshot(r).await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
    }
    let mut r = request(
        "https://localhost:8443",
        "localhost:8443",
        br#"{"token":"a","interface":"wwan0","profile":"download","url":"http://127.0.0.1"}"#
            .to_vec(),
    );
    *r.uri_mut() = "/api/network/v1/test".parse().unwrap();
    assert_eq!(
        router(a).oneshot(r).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
}
#[tokio::test]
async fn airsim_relay_commands_are_never_accepted_from_the_browser_api() {
    // No Core socket exists: a refusal must come from Edge itself, before any forwarding.
    let dir = tempfile::tempdir().unwrap();
    for command in [
        r#"{"op":"airsim_poll","ticket":"00000000000000000000000000000000"}"#,
        r#"{"op":"airsim_pcm_pulse","ticket":"00000000000000000000000000000000","close":false}"#,
        r#"{"op":"airsim_pcm_open","preface":"AIRSIMVWL1 1 nonce signature\n","peer":"127.0.0.1"}"#,
        r#"{"op":"airsim_pairing","method":"GET","target":"/pair/v1/info","body":"","peer":"127.0.0.1"}"#,
        r#"{"op":"airsim_control","method":"GET","target":"/v1/health","version":"1","timestamp":"1","nonce":"nonce-abc","signature":"s","body":"","peer":"127.0.0.1"}"#,
        r#"{"op":"nas_bluetooth","request":{"op":"airsim_pairing","method":"GET","target":"/pair/v1/info","body":"","peer":"127.0.0.1"}}"#,
        r#"{"op":"nas_bluetooth","request":{"op":"airsim_pcm_pulse","ticket":"00000000000000000000000000000000","close":false}}"#,
    ] {
        let body = format!(r#"{{"protocol":2,"id":"a","command":{command}}}"#).into_bytes();
        let response = router(app(dir.path().join("absent.sock")))
            .oneshot(request("https://localhost:8443", "localhost:8443", body))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{command}");
    }
}
#[tokio::test]
async fn valid_core_response_is_forwarded_but_wrong_id_version_and_size_are_not() {
    for case in 0..4 {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("core.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let a = app(path);
        let task = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let len = stream.read_u32().await.unwrap() as usize;
            let mut bytes = vec![0; len];
            stream.read_exact(&mut bytes).await.unwrap();
            assert_eq!(parse_auth_request(&bytes).unwrap().id, "a");
            if case == 3 {
                stream.write_u32(MAX_FRAME as u32 + 1).await.unwrap();
                return;
            }
            let response=serde_json::to_vec(&serde_json::json!({"protocol":if case==2 {1}else{2},"id":if case==1 {"wrong"}else{"a"},"result":{"ok":true}})).unwrap();
            stream.write_u32(response.len() as u32).await.unwrap();
            stream.write_all(&response).await.unwrap();
        });
        let response = router(a)
            .oneshot(request(
                "https://localhost:8443",
                "localhost:8443",
                br#"{"protocol":2,"id":"a","command":{"op":"identity"}}"#.to_vec(),
            ))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            if case == 0 {
                StatusCode::OK
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            }
        );
        task.await.unwrap();
    }
}
#[tokio::test]
async fn changed_core_uid_or_writable_parent_is_rejected_without_connecting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.sock");
    let _listener = UnixListener::bind(&path).unwrap();
    let mut a = app(path);
    a.uid = a.uid.wrapping_add(1);
    assert!(forward(&a, b"synthetic", "id").await.is_err());
    a.uid = std::fs::metadata(dir.path()).unwrap().uid();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(forward(&a, b"synthetic", "id").await.is_err());
}
#[test]
fn config_rejects_unrestricted_binds_credentials_and_noncanonical_origins() {
    let mut c = Config {
        additional_origins: Vec::new(),
        additional_listen_ips: Vec::new(),
        captive_listen: None,
        media_worker_socket: None,
        listen: "127.0.0.1:8443".parse().unwrap(),
        origin: "https://localhost:8443".into(),
        core_socket: "/tmp/synthetic.sock".into(),
        core_uid: 0,
        tls_directory: "/tmp/synthetic".into(),
        legacy_compat: false,
    };
    assert_eq!(c.authority().unwrap(), "localhost:8443");
    for origin in [
        "http://localhost:8443",
        "https://localhost:8443/",
        "https://u:p@localhost:8443",
        "https://localhost:8443/?x=1",
    ] {
        c.origin = origin.into();
        assert!(c.authority().is_err());
    }
    c.origin = "https://localhost:8443".into();
    for address in ["0.0.0.0:8443", "8.8.8.8:8443", "127.0.0.1:0"] {
        c.listen = address.parse().unwrap();
        assert!(c.authority().is_err());
    }
    c.listen = "[fd00::1]:8443".parse().unwrap();
    c.origin = "https://[fd00::1]:8443".into();
    assert!(c.authority().is_ok());
}

#[test]
fn configured_media_and_extra_listeners_stay_private_explicit_and_unique() {
    let mut c = Config {
        listen: "127.0.0.1:8443".parse().unwrap(),
        origin: "https://localhost:8443".into(),
        core_socket: "/run/core/core.sock".into(),
        core_uid: 986,
        tls_directory: "/private/tls".into(),
        legacy_compat: false,
        media_worker_socket: Some("/run/media/worker.sock".into()),
        additional_listen_ips: vec!["127.0.0.2".parse().unwrap()],
        captive_listen: None,
        additional_origins: Vec::new(),
    };
    assert!(c.authority().is_ok());
    for path in ["relative.sock", "/run/../worker.sock", "/run/./worker.sock"] {
        c.media_worker_socket = Some(path.into());
        assert!(c.authority().is_err());
    }
    c.media_worker_socket = Some("/run/media/worker.sock".into());
    for addresses in [
        vec!["0.0.0.0"],
        vec!["8.8.8.8"],
        vec!["127.0.0.1"],
        vec!["127.0.0.2", "127.0.0.2"],
        vec!["::1"],
    ] {
        c.additional_listen_ips = addresses.into_iter().map(|v| v.parse().unwrap()).collect();
        assert!(c.authority().is_err());
    }
    c.additional_listen_ips = Vec::new();
    c.media_worker_socket = None;
    let bytes = serde_json::to_vec(&c).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(value.get("additional_listen_ips").is_none());
    assert!(value.get("media_worker_socket").is_none());
}
#[test]
fn tls_material_is_private_and_never_overwritten() {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("tls");
    init_tls(&dir, "localhost").unwrap();
    let key = std::fs::read(dir.join("key.der")).unwrap();
    assert!(tls(&dir).is_ok());
    assert!(init_tls(&dir, "localhost").is_err());
    assert_eq!(std::fs::read(dir.join("key.der")).unwrap(), key);
    std::fs::set_permissions(dir.join("key.der"), std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(tls(&dir).is_err());
}
#[test]
fn admission_rate_is_bounded_and_recovers_at_next_window() {
    let mut rate = Rate {
        since: Instant::now(),
        remaining: 2,
    };
    assert!(rate.take());
    assert!(rate.take());
    assert!(!rate.take());
    rate.since = Instant::now() - Duration::from_secs(61);
    assert!(rate.take());
    assert_eq!(rate.remaining, 119);
}
#[tokio::test]
async fn legacy_is_explicit_origin_checked_and_missing_device_proof_never_reaches_core() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("not-listening.sock");
    fn legacy_request() -> Request {
        Request::builder()
            .method("POST")
            .uri("/v1/session")
            .header(header::HOST, "localhost:8443")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-rsh-legacy-compat", "1")
            .body(Body::from("{}".to_owned()))
            .unwrap()
    }
    let response = router(app(path.clone()))
        .oneshot(legacy_request())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let mut a = app(path);
    a.legacy_compat = true;
    let response = router(a.clone()).oneshot(legacy_request()).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
    let mut r = legacy_request();
    r.headers_mut().insert(
        header::ORIGIN,
        HeaderValue::from_static("https://evil.example"),
    );
    assert_eq!(
        router(a.clone()).oneshot(r).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let mut r = legacy_request();
    r.headers_mut()
        .insert("x-nsh-pq-signature", HeaderValue::from_static("synthetic"));
    assert_eq!(
        router(a).oneshot(r).await.unwrap().status(),
        StatusCode::NOT_IMPLEMENTED
    );
}
#[tokio::test]
async fn legacy_read_rejects_oversized_queries_before_forwarding() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app(dir.path().join("absent.sock"));
    a.legacy_compat = true;
    let mut body = br#"{"entity":"sms","after":null,"limit":1}"#.to_vec();
    body.resize(LEGACY_QUERY_MAX_BYTES + 1, b' ');
    let r = Request::builder()
        .method("POST")
        .uri("/compat/v1/read")
        .header(header::HOST, "localhost:8443")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {}", "a".repeat(64)))
        .header("x-rsh-legacy-compat", "1")
        .body(Body::from(body))
        .unwrap();
    assert_eq!(
        router(a).oneshot(r).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn legacy_capacity_does_not_consume_the_normal_api_budget() {
    let d = tempfile::tempdir().unwrap();
    let mut a = app(d.path().join("absent.sock"));
    a.legacy_compat = true;
    let _p1 = a.legacy_limit.acquire().await.unwrap();
    let _p2 = a.legacy_limit.acquire().await.unwrap();
    assert_eq!(a.limit.available_permits(), 8);
    a.legacy_rate.lock().unwrap().remaining = 0;
    let headers = axum::http::HeaderMap::new();
    let response = legacy_forward(&a, &headers, AuthCommand::Identity {}).await;
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(a.rate.lock().unwrap().remaining, 114);
}

#[test]
fn additional_origins_are_exact_unique_bounded_and_omitted_when_empty() {
    let mut c = Config {
        additional_origins: vec!["https://rustsimhub-0087.local:8443".into()],
        additional_listen_ips: Vec::new(),
        captive_listen: None,
        media_worker_socket: None,
        listen: "192.168.77.167:8443".parse().unwrap(),
        origin: "https://192.168.77.167:8443".into(),
        core_socket: "/tmp/synthetic.sock".into(),
        core_uid: 0,
        tls_directory: "/tmp/synthetic".into(),
        legacy_compat: false,
    };
    let pairs = c.origins().unwrap();
    assert_eq!(pairs[0].1, "192.168.77.167:8443");
    assert_eq!(
        pairs[1],
        (
            "https://rustsimhub-0087.local:8443".into(),
            "rustsimhub-0087.local:8443".into()
        )
    );
    for bad in [
        vec!["http://rustsimhub-0087.local:8443"],
        vec!["https://rustsimhub-0087.local:8443/"],
        vec!["https://u@rustsimhub-0087.local:8443"],
        vec!["https://192.168.77.167:8443"],
        vec!["https://a.local:8443", "https://a.local:8443"],
        vec![
            "https://a.local:8443",
            "https://b.local:8443",
            "https://c.local:8443",
        ],
    ] {
        c.additional_origins = bad.into_iter().map(String::from).collect();
        assert!(c.origins().is_err(), "{:?}", c.additional_origins);
    }
    c.additional_origins.clear();
    let value = serde_json::to_value(&c).unwrap();
    assert!(value.get("additional_origins").is_none());
}

#[tokio::test]
async fn wifi_authority_follows_only_this_socket_and_expires_with_its_listener() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app(dir.path().join("core.sock"));
    let dns = "stick.local:8443";
    let usb = "10.55.0.2:8443";
    let old = "192.168.7.12:8443";
    assert!(listeners::daily(dns));
    assert!(!listeners::daily(usb));
    a.origins = listeners::fixed_origins(
        &[dns, usb, old].map(|host| (format!("https://{host}").into(), host.into())),
    );
    let base = Router::new()
        .route("/api/v2", post(|| async { "ok" }))
        .layer(middleware::from_fn_with_state(a.clone(), boundary))
        .with_state(a);
    let check = |router: Router, host: &str, origin: &str| {
        let req = request(&format!("https://{origin}"), host, vec![]);
        async move { router.oneshot(req).await.unwrap().status() }
    };
    assert_eq!(check(base.clone(), old, old).await, StatusCode::FORBIDDEN);
    for i in 1..=12 {
        let new = format!("172.16.{i}.47:8443");
        let lease = Arc::new(listeners::wifi_origin(new.parse().unwrap()));
        let router = base.clone().layer(axum::Extension(Arc::downgrade(&lease)));
        for host in [dns, usb, &new] {
            assert_eq!(check(router.clone(), host, host).await, StatusCode::OK);
        }
        for (host, origin) in [
            (old, old),
            (dns, new.as_str()),
            (&new, dns),
            (&new, old),
            ("172.16.1.47:8444", "172.16.1.47:8444"),
            ("else.local:8443", "else.local:8443"),
        ] {
            assert_eq!(
                check(router.clone(), host, origin).await,
                StatusCode::FORBIDDEN
            );
        }
        assert_eq!(check(base.clone(), &new, &new).await, StatusCode::FORBIDDEN);
        drop(lease);
        assert_eq!(
            check(router.clone(), &new, &new).await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(check(router, dns, dns).await, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn host_selects_an_accepted_origin_and_the_origin_header_must_match_that_host() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app(dir.path().join("core.sock"));
    a.origins = Arc::from([
        (
            Box::<str>::from("https://192.168.100.1:8443"),
            Box::<str>::from("192.168.100.1:8443"),
        ),
        (
            Box::<str>::from("https://rustsimhub-0087.local:8443"),
            Box::<str>::from("rustsimhub-0087.local:8443"),
        ),
    ]);
    let router = axum::Router::new()
        .route("/api/v2", axum::routing::post(|| async { "ok" }))
        .layer(axum::middleware::from_fn_with_state(a.clone(), boundary))
        .with_state(a);
    let call = |host: &str, origin: &str| {
        axum::http::Request::post("/api/v2")
            .header(header::HOST, host)
            .header(header::ORIGIN, origin)
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-rustsimhub-request", "2")
            .body(Body::from("{}"))
            .unwrap()
    };
    for (host, origin, ok) in [
        (
            "rustsimhub-0087.local:8443",
            "https://rustsimhub-0087.local:8443",
            true,
        ),
        ("192.168.100.1:8443", "https://192.168.100.1:8443", true),
        // Mixed pairs are refused: the Origin must belong to the Host that was reached.
        (
            "192.168.100.1:8443",
            "https://rustsimhub-0087.local:8443",
            false,
        ),
        (
            "rustsimhub-0087.local:8443",
            "https://192.168.100.1:8443",
            false,
        ),
        ("evil.local:8443", "https://evil.local:8443", false),
    ] {
        let status = router
            .clone()
            .oneshot(call(host, origin))
            .await
            .unwrap()
            .status();
        assert_eq!(status.is_success(), ok, "{host} {origin} {status}");
    }
}

#[tokio::test]
async fn member_b_assets_use_existing_static_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let a = app(dir.path().join("absent.sock"));
    let existing = router(a.clone())
        .oneshot(
            Request::builder()
                .uri("/network.js")
                .header(header::HOST, "localhost:8443")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let csp = existing.headers()["content-security-policy"].clone();
    let permissions = existing.headers()["permissions-policy"].clone();
    for (path, expected) in [
        (
            "/test-center.js",
            include_bytes!("../web/test-center.js").as_slice(),
        ),
        (
            "/operation-receipt.js",
            include_bytes!("../web/operation-receipt.js").as_slice(),
        ),
        (
            "/configuration-state.js",
            include_bytes!("../web/configuration-state.js").as_slice(),
        ),
        (
            "/diagnostics.js",
            include_bytes!("../web/diagnostics.js").as_slice(),
        ),
        (
            "/usage-stats.js",
            include_bytes!("../web/usage-stats.js").as_slice(),
        ),
    ] {
        for (method, host, status) in [
            ("GET", "localhost:8443", StatusCode::OK),
            ("GET", "invalid.example", StatusCode::FORBIDDEN),
            ("POST", "localhost:8443", StatusCode::METHOD_NOT_ALLOWED),
        ] {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, host)
                .body(Body::empty())
                .unwrap();
            let response = router(a.clone()).oneshot(request).await.unwrap();
            assert_eq!(response.status(), status, "{method} {path} {host}");
            assert_eq!(response.headers()["cache-control"], "no-store");
            assert_eq!(response.headers()["x-content-type-options"], "nosniff");
            assert_eq!(response.headers()["content-security-policy"], csp);
            assert_eq!(response.headers()["permissions-policy"], permissions);
            if status == StatusCode::OK {
                assert_eq!(
                    response.headers()[header::CONTENT_TYPE],
                    "text/javascript; charset=utf-8"
                );
                let bytes = axum::body::to_bytes(response.into_body(), MAX_FRAME)
                    .await
                    .unwrap();
                assert_eq!(&bytes[..], expected);
            }
        }
    }
    for path in [
        "/web/test-center.js",
        "/test-center.js/extra",
        "/private.js",
    ] {
        let request = Request::builder()
            .uri(path)
            .header(header::HOST, "localhost:8443")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            router(a.clone()).oneshot(request).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
    }
}

#[test]
fn saturation_keeps_hangup_and_observation_slots_separate() {
    let mut budget = ApiRate::new();
    for _ in 0..114 {
        assert!(budget.take());
    }
    assert!(!budget.take());
    let token = "a".repeat(64);
    let status = AuthCommand::CallStatus {
        token: token.clone(),
    };
    let prepare = |action| AuthCommand::PrepareCall {
        token: token.clone(),
        line_epoch: 1,
        idempotency_key: "test".into(),
        action,
        call_id: Some("a".repeat(36)),
        payload: String::new(),
    };
    let submit = |urgent| AuthCommand::SubmitCall {
        token: token.clone(),
        operation_id: "b".repeat(36),
        lease: None,
        urgent,
    };
    use rustsimhub_domain::CallAction;
    assert!(!budget.take_cleanup(&prepare(CallAction::Dial)));
    assert!(!budget.take_cleanup(&submit(false)));
    assert!(!budget.take_cleanup(&AuthCommand::Identity {}));
    let line = AuthCommand::LineStatus {
        token: token.clone(),
    };
    let previous = AuthCommand::CallOperation {
        token: token.clone(),
        operation_id: "c".repeat(36),
    };
    for read in [&previous, &line] {
        assert!(budget.take_cleanup(read));
        assert!(!budget.take_cleanup(read));
    }
    for _ in 0..2 {
        assert!(budget.take_cleanup(&status));
    }
    assert!(!budget.take_cleanup(&status));
    assert!(budget.take_cleanup(&prepare(CallAction::Hangup)));
    assert!(!budget.take_cleanup(&prepare(CallAction::Hangup)));
    assert!(budget.take_cleanup(&submit(true)));
    assert!(!budget.take_cleanup(&submit(true)));
    budget.since = Instant::now() - Duration::from_secs(61);
    assert!(budget.take());
    assert!(budget.take_cleanup(&submit(true)));
}

#[tokio::test]
async fn saturated_api_only_passes_cleanup_to_core_once() {
    let dir = tempfile::tempdir().unwrap();
    let a = app(dir.path().join("absent.sock"));
    a.rate.lock().unwrap().remaining = 0;
    let submit = |urgent| {
        let body = serde_json::json!({
            "protocol": 2, "id": "a",
            "command": {
                "op": "submit_call", "token": "b".repeat(64), "urgent": urgent,
                "lease": null, "operation_id": "c".repeat(36)
            }
        });
        request(
            "https://localhost:8443",
            "localhost:8443",
            body.to_string().into_bytes(),
        )
    };
    let send = |r| router(a.clone()).oneshot(r);
    let limited = StatusCode::TOO_MANY_REQUESTS;
    let oversized = request("https://localhost:8443", "localhost:8443", vec![0; 2049]);
    assert_eq!(send(oversized).await.unwrap().status(), limited);
    assert_eq!(send(submit(false)).await.unwrap().status(), limited);
    // No Core socket exists. Even an urgent command must reach Core for authorization.
    assert_eq!(
        send(submit(true)).await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(send(submit(true)).await.unwrap().status(), limited);
}

#[tokio::test]
async fn legacy_read_rejects_malformed_utf8_unknown_fields_and_invalid_bounds_before_forwarding() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = app(dir.path().join("absent.sock"));
    a.legacy_compat = true;
    let send = |body: Vec<u8>| {
        let r = Request::builder()
            .method("POST")
            .uri("/compat/v1/read")
            .header(header::HOST, "localhost:8443")
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, format!("Bearer {}", "a".repeat(64)))
            .header("x-rsh-legacy-compat", "1")
            .body(Body::from(body))
            .unwrap();
        router(a.clone()).oneshot(r)
    };
    for bad in [
        Vec::new(),
        vec![0xff, 0xfe],
        br#"{"entity":"sms","after":null,"limit":1,"extra":true}"#.to_vec(),
        br#"{"entity":"sms","after":null,"limit":0}"#.to_vec(),
        br#"{"entity":"sms","after":null,"limit":17}"#.to_vec(),
        br#"{"entity":"sms_detail","after":null,"limit":1}"#.to_vec(),
        br#"{"entity":"sms","after":null,"limit":1,"record_id":"abc"}"#.to_vec(),
    ] {
        assert_eq!(send(bad).await.unwrap().status(), StatusCode::BAD_REQUEST);
    }
}
