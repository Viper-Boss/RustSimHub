// SPDX-License-Identifier: AGPL-3.0-only
//! Persistent HTTP entry. Only the direct USB connection can submit first-owner setup.
use super::*;
use std::{collections::BTreeMap, net::Ipv4Addr};

const USB_HOST: &str = "10.55.0.2";
const USB_ORIGIN: &str = "http://10.55.0.2";
const USB_COMPUTER: Ipv4Addr = Ipv4Addr::new(10, 55, 0, 1);

fn setup_command(command: &AuthCommand) -> bool {
    matches!(
        command,
        AuthCommand::Identity { .. }
            | AuthCommand::SetupChallenge { .. }
            | AuthCommand::SetupFinish { .. }
    )
}

#[derive(Clone)]
struct UsbSetup {
    app: App,
    credential: Option<Arc<str>>,
}

async fn setup_api(State(setup): State<UsbSetup>, body: Bytes) -> Response {
    if body.is_empty() || body.len() > rustsimhub_wire::MAX_FRAME {
        return denied(StatusCode::BAD_REQUEST);
    }
    let Ok(text) = std::str::from_utf8(&body) else {
        return denied(StatusCode::BAD_REQUEST);
    };
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(text) else {
        return denied(StatusCode::BAD_REQUEST);
    };
    let Some(command) = value["command"].as_object_mut() else {
        return denied(StatusCode::BAD_REQUEST);
    };
    match command.get("op").and_then(serde_json::Value::as_str) {
        Some("identity") => {}
        Some("setup_challenge" | "setup_finish") => {
            if command.contains_key("setup_code") {
                return denied(StatusCode::BAD_REQUEST);
            }
            let Some(credential) = &setup.credential else {
                return denied(StatusCode::SERVICE_UNAVAILABLE);
            };
            command.insert("setup_code".into(), credential.as_ref().into());
        }
        _ => return denied(StatusCode::NOT_FOUND),
    }
    let Ok(forwarded) = serde_json::to_vec(&value) else {
        return denied(StatusCode::BAD_REQUEST);
    };
    let Ok(request) = parse_auth_request(&forwarded) else {
        return denied(StatusCode::BAD_REQUEST);
    };
    if !setup_command(&request.command) {
        return denied(StatusCode::NOT_FOUND);
    }
    let Ok(_permit) = setup.app.limit.try_acquire() else {
        return denied(StatusCode::SERVICE_UNAVAILABLE);
    };
    if !setup.app.rate.lock().is_ok_and(|mut rate| rate.take()) {
        return denied(StatusCode::TOO_MANY_REQUESTS);
    }
    match forward(&setup.app, &forwarded, &request.id).await {
        Ok(reply) => ([(header::CONTENT_TYPE, "application/json")], reply).into_response(),
        Err(_) => denied(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn usb_boundary(req: Request, next: Next) -> Response {
    let valid = {
        let headers = req.headers();
        let header_is = |name: &str, value: &str| {
            headers.get_all(name).iter().count() == 1
                && headers.get(name).is_some_and(|v| v == value)
        };
        header_is("host", USB_HOST)
            && req.uri().query().is_none()
            && (req.uri().path() != "/api/v2"
                || (header_is("origin", USB_ORIGIN)
                    && header_is("content-type", "application/json")
                    && header_is("x-rustsimhub-request", "2")))
    };
    let mut response = if valid {
        next.run(req).await
    } else {
        denied(StatusCode::FORBIDDEN)
    };
    for (name, value) in [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("x-frame-options", "DENY"),
        ("content-security-policy", "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"),
    ] {
        response.headers_mut().insert(name, HeaderValue::from_static(value));
    }
    response
}

fn redirect(location: HeaderValue) -> Response {
    (
        StatusCode::TEMPORARY_REDIRECT,
        [
            (header::LOCATION, location),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
    )
        .into_response()
}

fn usb_router(app: App, manage: HeaderValue, credential: Option<Arc<str>>) -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { axum::response::Html(include_str!("../web/usb-first-owner.html")) }),
        )
        .route("/manage", get(move || async { redirect(manage) }))
        .route(
            "/usb-first-owner.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../web/usb-first-owner.js"),
                )
            }),
        )
        .route(
            "/password.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("../web/password.js"),
                )
            }),
        )
        .route(
            "/style.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("../web/style.css"),
                )
            }),
        )
        .route("/api/v2", post(setup_api))
        .layer(DefaultBodyLimit::max(8 * 1024))
        .layer(middleware::from_fn(usb_boundary))
        .with_state(UsbSetup { app, credential })
}

fn lan_router(ip: Ipv4Addr, port: u16, follow: bool, daily: HeaderValue) -> Router {
    let address = ip.to_string();
    let (origin, _) = listeners::wifi_origin(SocketAddr::from((ip, port)));
    Router::new().route(
        "/",
        get(move |headers: axum::http::HeaderMap| async move {
            let exact_ip = headers.get_all(header::HOST).iter().count() == 1
                && headers.get(header::HOST).is_some_and(|host| {
                    host == address.as_str() || host == format!("{address}:80").as_str()
                });
            if follow && exact_ip {
                redirect(
                    HeaderValue::from_str(&format!("{origin}/")).expect("numeric socket address"),
                )
            } else {
                redirect(daily)
            }
        }),
    )
}

async fn handle(listener: TcpListener, router: Router, usb: bool) -> std::io::Result<()> {
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            _ = tasks.join_next(), if !tasks.is_empty() => {}
            accepted = listener.accept() => {
                let (stream, peer) = accepted?;
                if tasks.len() >= 8 || (usb && peer.ip() != USB_COMPUTER) {
                    continue;
                }
                let service = TowerToHyperService::new(router.clone());
                tasks.spawn(async move {
                    let mut http = hyper::server::conn::http1::Builder::new();
                    http.keep_alive(false).timer(TokioTimer::new())
                        .header_read_timeout(Duration::from_secs(3)).max_headers(24).max_buf_size(12_288);
                    let _ = timeout(Duration::from_secs(20), http.serve_connection(TokioIo::new(stream), service)).await;
                });
            }
        }
    }
}

pub(super) fn run(config: Config, origins: Arc<[(Box<str>, Box<str>)]>) -> Result<()> {
    if config.captive_listen.is_some() {
        return Err("setup HTTP requires the daily Edge configuration");
    }
    let location = |origin: &str| {
        HeaderValue::from_str(&format!("{origin}/")).map_err(|_| "invalid management location")
    };
    let daily = location(&origins[0].0)?;
    let usb_location = origins
        .iter()
        .find(|(_, authority)| authority.starts_with("10.55.0.2:"))
        .map_or(Ok(daily.clone()), |(origin, _)| location(origin))?;
    let app = App {
        origins,
        socket: Arc::new(config.core_socket),
        uid: config.core_uid,
        limit: Arc::new(Semaphore::new(2)),
        rate: Arc::new(Mutex::new(crate::linux::ApiRate::independent())),
        legacy_compat: false,
        legacy_rate: Arc::new(Mutex::new(Rate {
            since: Instant::now(),
            remaining: 0,
        })),
        legacy_limit: Arc::new(Semaphore::new(0)),
        media: None,
        nas_bluetooth: false,
        updates: None,
    };
    let credential = std::env::var_os("CREDENTIALS_DIRECTORY")
        .and_then(|dir| std::fs::read_to_string(PathBuf::from(dir).join("owner-setup")).ok())
        .and_then(|data| {
            let code = data.trim();
            (code.len() == 64 && code.bytes().all(|v| v.is_ascii_hexdigit()))
                .then(|| Arc::from(code))
        });
    let follow = listeners::daily(&app.origins[0].1);
    let usb = usb_router(app, usb_location, credential);
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "runtime unavailable")?
        .block_on(async {
            let mut listeners: BTreeMap<Ipv4Addr, tokio::task::JoinHandle<std::io::Result<()>>> =
                BTreeMap::new();
            loop {
                let mut wanted = addresses::wlan0();
                wanted.retain(|ip| *ip != addresses::USB0);
                wanted.push(addresses::USB0);
                listeners.retain(|ip, task| {
                    let keep = wanted.contains(ip) && !task.is_finished();
                    if !keep {
                        task.abort();
                    }
                    keep
                });
                for ip in wanted {
                    if listeners.contains_key(&ip) {
                        continue;
                    }
                    let direct = ip == addresses::USB0;
                    let interface = if direct {
                        b"usb0".as_slice()
                    } else {
                        b"wlan0".as_slice()
                    };
                    match listeners::bind_interface(SocketAddr::from((ip, 80)), interface) {
                        Ok(listener) => {
                            let routes = if direct {
                                usb.clone()
                            } else {
                                lan_router(ip, config.listen.port(), follow, daily.clone())
                            };
                            listeners.insert(ip, tokio::spawn(handle(listener, routes, direct)));
                        }
                        Err(error)
                            if matches!(
                                error.kind(),
                                std::io::ErrorKind::AddrNotAvailable | std::io::ErrorKind::NotFound
                            ) => {}
                        Err(error) => eprintln!("setup HTTP bind {ip}: {error}"),
                    }
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;

    #[tokio::test]
    async fn lan_redirect_uses_bound_ip_only_for_exact_numeric_host() {
        let daily = HeaderValue::from_static("https://stick.local:8443/");
        for (host, follow, by_ip) in [
            ("192.168.33.4", true, true),
            ("192.168.33.4:80", true, true),
            ("192.168.33.4", false, false),
            ("192.168.33.40", true, false),
            ("stick.local", true, false),
            ("else.local", true, false),
        ] {
            let routes = lan_router("192.168.33.4".parse().unwrap(), 8443, follow, daily.clone());
            let req = Request::builder()
                .uri("/")
                .header(header::HOST, host)
                .body(axum::body::Body::empty())
                .unwrap();
            let reply = routes.oneshot(req).await.unwrap();
            assert_eq!(reply.status(), StatusCode::TEMPORARY_REDIRECT);
            assert_eq!(
                reply.headers()[header::LOCATION],
                if by_ip {
                    "https://192.168.33.4:8443/"
                } else {
                    daily.to_str().unwrap()
                }
            );
        }
    }

    #[tokio::test]
    async fn setup_http_forwards_only_first_owner_commands_from_the_usb_origin() {
        let dir = tempfile::tempdir().unwrap();
        let routes = usb_router(
            super::super::tests::app(dir.path().join("absent.sock")),
            HeaderValue::from_static("https://10.55.0.2:8443/"),
            None,
        );
        for (host, origin, command, expected) in [
            (
                USB_HOST,
                USB_ORIGIN,
                "identity",
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                USB_HOST,
                "http://example.com",
                "identity",
                StatusCode::FORBIDDEN,
            ),
            ("example.com", USB_ORIGIN, "identity", StatusCode::FORBIDDEN),
            (
                USB_HOST,
                USB_ORIGIN,
                "setup_open_challenge",
                StatusCode::NOT_FOUND,
            ),
        ] {
            let mut value = serde_json::json!({"op": command});
            if command == "setup_open_challenge" {
                value["public_key"] = serde_json::json!(vec![7; 32]);
            }
            let body = serde_json::to_vec(
                &serde_json::json!({"protocol": 2, "id": "setup-test", "command": value}),
            )
            .unwrap();
            let req = super::super::tests::request(origin, host, body);
            assert_eq!(
                routes.clone().oneshot(req).await.unwrap().status(),
                expected
            );
        }
    }

    #[tokio::test]
    async fn usb_landing_and_management_target_remain_available() {
        let dir = tempfile::tempdir().unwrap();
        let routes = usb_router(
            super::super::tests::app(dir.path().join("absent.sock")),
            HeaderValue::from_static("https://10.55.0.2:8443/"),
            None,
        );
        for (path, expected) in [
            ("/", StatusCode::OK),
            ("/manage", StatusCode::TEMPORARY_REDIRECT),
        ] {
            let request = Request::builder()
                .uri(path)
                .header("Host", USB_HOST)
                .body(axum::body::Body::empty())
                .unwrap();
            let reply = routes.clone().oneshot(request).await.unwrap();
            assert_eq!(reply.status(), expected);
            assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
            if path == "/manage" {
                assert_eq!(reply.headers()[header::LOCATION], "https://10.55.0.2:8443/");
            }
        }
    }

    #[tokio::test]
    async fn usb_setup_supplies_the_private_credential_without_accepting_one_from_the_browser() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("core.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let secret = "1".repeat(64);
        let routes = usb_router(
            super::super::tests::app(path),
            HeaderValue::from_static("https://10.55.0.2:8443/"),
            Some(Arc::from(secret.as_str())),
        );
        let mut body = serde_json::json!({"protocol":2,"id":"usb-test","command":{
            "op":"setup_challenge","public_key":vec![7;32],"setup_code":"2".repeat(64),
        }});
        let request =
            super::super::tests::request(USB_ORIGIN, USB_HOST, serde_json::to_vec(&body).unwrap());
        assert_eq!(
            routes.clone().oneshot(request).await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
        let worker = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let length = stream.read_u32().await.unwrap() as usize;
            let mut bytes = vec![0; length];
            stream.read_exact(&mut bytes).await.unwrap();
            let sent: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(sent["command"]["setup_code"], secret);
            let reply = br#"{"protocol":2,"id":"usb-test","result":{"issued":true}}"#;
            stream.write_u32(reply.len() as u32).await.unwrap();
            stream.write_all(reply).await.unwrap();
        });
        body["command"]
            .as_object_mut()
            .unwrap()
            .remove("setup_code");
        let request =
            super::super::tests::request(USB_ORIGIN, USB_HOST, serde_json::to_vec(&body).unwrap());
        let reply = routes.oneshot(request).await.unwrap();
        assert_eq!(reply.status(), StatusCode::OK);
        let response = axum::body::to_bytes(reply.into_body(), 1024).await.unwrap();
        assert!(!std::str::from_utf8(&response)
            .unwrap()
            .contains(&"1".repeat(64)));
        worker.await.unwrap();
    }
}
