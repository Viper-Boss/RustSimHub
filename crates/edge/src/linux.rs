// SPDX-License-Identifier: AGPL-3.0-only
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use rustsimhub_wire::{
    check_len, parse_auth_request, parse_legacy_query, AuthCommand, Response as CoreResponse,
    AUTH_PROTOCOL, MAX_FRAME,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    net::SocketAddr,
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, UnixStream},
    sync::Semaphore,
    task::JoinSet,
    time::timeout,
};
use tokio_rustls::{
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    },
    TlsAcceptor,
};
type Result<T> = std::result::Result<T, &'static str>;
mod addresses;
mod airsim;
mod auto_update;
mod captive;
mod installation;
mod listeners;
mod media;
mod nas_transport;
mod network_test;
mod sip;
mod update_preview;
mod usage_count;
mod usb_setup;

#[derive(Deserialize, serde::Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Config {
    listen: SocketAddr,
    origin: String,
    core_socket: PathBuf,
    core_uid: u32,
    tls_directory: PathBuf,
    #[serde(default)]
    legacy_compat: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    media_worker_socket: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    additional_listen_ips: Vec<std::net::IpAddr>,
    /// Other exact origins served by this listener, e.g. the fixed `.local` name
    /// next to an IP origin. Each must pass the same checks as `origin`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    additional_origins: Vec<String>,
    /// Plain-HTTP first-setup page (setup edge only); the AP firewall forwards port 80 here
    /// only while the open hotspot is up. Fixed value, see `captive::LISTEN`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    captive_listen: Option<SocketAddr>,
}
fn origin_authority(origin: &str) -> Result<String> {
    let uri: axum::http::Uri = origin.parse().map_err(|_| "invalid origin")?;
    let authority = uri.authority().ok_or("invalid origin")?;
    if uri.scheme_str() != Some("https")
        || authority.as_str().contains('@')
        || uri.path_and_query().is_some_and(|v| v.as_str() != "/")
        || origin != format!("https://{authority}")
        || origin.len() > 255
    {
        return Err("invalid origin");
    }
    Ok(authority.as_str().to_owned())
}
impl Config {
    /// Primary origin first, then the additional ones; every Host/Origin pair the
    /// listener accepts. Any invalid, duplicate or excess origin rejects the config.
    fn origins(&self) -> Result<Vec<(String, String)>> {
        let mut pairs = vec![(self.origin.clone(), self.authority()?)];
        if self.additional_origins.len() > 2 {
            return Err("too many additional origins");
        }
        for origin in &self.additional_origins {
            let authority = origin_authority(origin)?;
            if pairs.iter().any(|(o, a)| o == origin || *a == authority) {
                return Err("duplicate origin");
            }
            pairs.push((origin.clone(), authority));
        }
        Ok(pairs)
    }
    fn authority(&self) -> Result<String> {
        let authority = origin_authority(&self.origin)?;
        let ip = self.listen.ip();
        let local = match ip {
            std::net::IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local(),
            std::net::IpAddr::V6(v) => {
                v.is_loopback() || v.is_unique_local() || v.is_unicast_link_local()
            }
        };
        if !local || self.listen.port() == 0 || self.origin.len() > 255 {
            return Err("explicit local bind required");
        }
        if self.additional_listen_ips.len() > 3
            || self
                .additional_listen_ips
                .iter()
                .enumerate()
                .any(|(i, ip)| {
                    *ip == self.listen.ip()
                        || self.additional_listen_ips[..i].contains(ip)
                        || !match ip {
                            std::net::IpAddr::V4(v) => {
                                v.is_private() || v.is_loopback() || v.is_link_local()
                            }
                            std::net::IpAddr::V6(v) => {
                                v.is_loopback() || v.is_unique_local() || v.is_unicast_link_local()
                            }
                        }
                })
        {
            return Err("invalid additional listen address");
        }
        if let Some(path) = &self.media_worker_socket {
            if !self.listen.is_ipv4()
                || self.additional_listen_ips.iter().any(|ip| !ip.is_ipv4())
                || !path.is_absolute()
                || path
                    .to_str()
                    .is_none_or(|v| v.len() > 100 || v.split('/').any(|c| matches!(c, "." | "..")))
            {
                return Err("explicit IPv4 media socket required");
            }
        }
        Ok(authority)
    }
}
struct Rate {
    since: Instant,
    remaining: u16,
}
impl Rate {
    fn take(&mut self) -> bool {
        if self.since.elapsed() >= Duration::from_secs(60) {
            self.since = Instant::now();
            self.remaining = 120;
        }
        if self.remaining == 0 {
            return false;
        }
        self.remaining -= 1;
        true
    }
}
// Keep six of the existing 120 slots for ending a call and checking its outcome.
// Core still verifies the prepared action, session and lease. Reads cannot spend
// either of the two write slots, even while a ringing call is polled.
struct ApiRate {
    reserve: bool,
    since: Instant,
    remaining: u16,
    prepare: bool,
    submit: bool,
    previous_operation: bool,
    line: bool,
    observations: u8,
}
impl ApiRate {
    fn new() -> Self {
        Self::window(true)
    }
    fn independent() -> Self {
        Self::window(false)
    }
    fn window(reserve: bool) -> Self {
        Self {
            reserve,
            since: Instant::now(),
            remaining: if reserve { 114 } else { 120 },
            prepare: reserve,
            submit: reserve,
            previous_operation: reserve,
            line: reserve,
            observations: if reserve { 2 } else { 0 },
        }
    }
    fn take(&mut self) -> bool {
        if self.since.elapsed() >= Duration::from_secs(60) {
            *self = Self::window(self.reserve);
        }
        if self.remaining == 0 {
            return false;
        }
        self.remaining -= 1;
        true
    }
    fn take_cleanup(&mut self, command: &AuthCommand) -> bool {
        match command {
            AuthCommand::PrepareCall {
                action: rustsimhub_domain::CallAction::Hangup,
                call_id: Some(_),
                payload,
                ..
            } if payload.is_empty() => std::mem::take(&mut self.prepare),
            AuthCommand::SubmitCall { urgent: true, .. } => std::mem::take(&mut self.submit),
            // DailyPhone reads the previous operation and SIM before preparing hangup.
            AuthCommand::CallOperation { .. } => std::mem::take(&mut self.previous_operation),
            AuthCommand::LineStatus { .. } => std::mem::take(&mut self.line),
            AuthCommand::CallStatus { .. } | AuthCommand::CallDetail { .. }
                if self.observations > 0 =>
            {
                self.observations -= 1;
                true
            }
            _ => false,
        }
    }
}
#[derive(Clone)]
struct App {
    /// Accepted (origin, authority) pairs; Host selects the pair, Origin must match it.
    origins: Arc<[(Box<str>, Box<str>)]>,
    socket: Arc<PathBuf>,
    uid: u32,
    limit: Arc<Semaphore>,
    rate: Arc<Mutex<ApiRate>>,
    legacy_compat: bool,
    legacy_rate: Arc<Mutex<Rate>>,
    legacy_limit: Arc<Semaphore>,
    media: Option<Arc<media::Bridge>>,
    nas_bluetooth: bool,
    updates: Option<Arc<auto_update::Updates>>,
}
fn socket_safe(path: &Path, uid: u32) -> Result<()> {
    let m = std::fs::symlink_metadata(path).map_err(|_| "core unavailable")?;
    let p = std::fs::symlink_metadata(path.parent().ok_or("invalid socket")?)
        .map_err(|_| "core unavailable")?;
    if !m.file_type().is_socket()
        || m.uid() != uid
        || !p.is_dir()
        || p.uid() != uid
        || p.mode() & 0o022 != 0
    {
        return Err("unsafe core socket");
    }
    Ok(())
}
async fn forward(app: &App, body: &[u8], id: &str) -> Result<Vec<u8>> {
    forward_body(app, body, id, None).await
}
async fn forward_body(app: &App, body: &[u8], id: &str, upload: Option<&[u8]>) -> Result<Vec<u8>> {
    socket_safe(&app.socket, app.uid)?;
    timeout(Duration::from_secs(15), async {
        let mut stream = UnixStream::connect(app.socket.as_ref())
            .await
            .map_err(|_| "core unavailable")?;
        if stream.peer_cred().map_err(|_| "core unavailable")?.uid() != app.uid {
            return Err("core identity changed");
        }
        stream
            .write_u32(body.len() as u32)
            .await
            .map_err(|_| "core unavailable")?;
        stream
            .write_all(body)
            .await
            .map_err(|_| "core unavailable")?;
        if let Some(upload) = upload {
            stream
                .write_all(upload)
                .await
                .map_err(|_| "core unavailable")?;
            stream.shutdown().await.map_err(|_| "core unavailable")?;
        }
        let len = check_len(stream.read_u32().await.map_err(|_| "core unavailable")?)
            .map_err(|_| "invalid core reply")?;
        let mut reply = vec![0; len];
        stream
            .read_exact(&mut reply)
            .await
            .map_err(|_| "core unavailable")?;
        let parsed: CoreResponse =
            serde_json::from_slice(&reply).map_err(|_| "invalid core reply")?;
        if parsed.id != id || parsed.protocol != AUTH_PROTOCOL {
            return Err("invalid core reply");
        }
        Ok(reply)
    })
    .await
    .map_err(|_| "core timeout")?
}
fn denied(status: StatusCode) -> Response {
    (
        status,
        axum::Json(serde_json::json!({"error":"request_denied"})),
    )
        .into_response()
}
async fn api(State(app): State<App>, body: Bytes) -> Response {
    let permit = match app.limit.try_acquire() {
        Ok(v) => v,
        Err(_) => return denied(StatusCode::SERVICE_UNAVAILABLE),
    };
    let ordinary = app.rate.lock().is_ok_and(|mut r| r.take());
    // During saturation only parse short control frames, never a large body.
    if !ordinary && body.len() > 2048 {
        return denied(StatusCode::TOO_MANY_REQUESTS);
    }
    let request = match parse_auth_request(&body) {
        Ok(r) => r,
        Err(_) if !ordinary => return denied(StatusCode::TOO_MANY_REQUESTS),
        Err(_) => return denied(StatusCode::BAD_REQUEST),
    };
    if !ordinary
        && !app
            .rate
            .lock()
            .is_ok_and(|mut r| r.take_cleanup(&request.command))
    {
        return denied(StatusCode::TOO_MANY_REQUESTS);
    }
    // A remote media adapter must prove the actual DTLS peer before issuing a bearer.
    if matches!(
        request.command,
        AuthCommand::IssueMedia { .. }
            | AuthCommand::CheckMediaLease { .. }
            | AuthCommand::CheckMediaPreflight { .. }
            | AuthCommand::AuthorizeUpdatePreview { .. }
            | AuthCommand::SubmitUpdateUpload { .. }
            | AuthCommand::UpdatePreferences { .. }
            // These carry the peer address Edge observed on the AirSIM ports.
            // A page could name any address, so they never come from the browser API.
            | AuthCommand::SipAgent { .. }
            | AuthCommand::AirsimPairing { .. }
            | AuthCommand::AirsimControl { .. }
            | AuthCommand::NasOwnerChallenge { .. }
            | AuthCommand::NasOwnerFinish { .. }
            | AuthCommand::AirsimPoll { .. }
            | AuthCommand::AirsimPcmOpen { .. }
            | AuthCommand::AirsimPcmPulse { .. }
    ) {
        return denied(StatusCode::FORBIDDEN);
    }
    if let AuthCommand::NasBluetooth { request } = &request.command {
        if !matches!(
            request.as_ref(),
            AuthCommand::AirsimStatus { .. }
                | AuthCommand::AirsimConfigure { .. }
                | AuthCommand::AirsimOpenPairing { .. }
                | AuthCommand::AirsimClosePairing { .. }
                | AuthCommand::AirsimRevoke { .. }
        ) {
            return denied(StatusCode::FORBIDDEN);
        }
    }
    let result = forward(&app, &body, &request.id).await;
    drop(permit);
    match result {
        Ok(reply) => ([(header::CONTENT_TYPE, "application/json")], reply).into_response(),
        Err(_) => denied(StatusCode::SERVICE_UNAVAILABLE),
    }
}
async fn boundary(State(app): State<App>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    // The listener owns this origin. A keep-alive connection must not extend its lease.
    let wifi = req.extensions().get::<listeners::WifiOrigin>();
    let current = wifi.and_then(|lease| lease.upgrade());
    let pair = (headers.get_all(header::HOST).iter().count() == 1)
        .then(|| headers.get(header::HOST))
        .flatten()
        .and_then(|v| {
            app.origins
                .iter()
                .chain(current.as_deref())
                .find(|(_, a)| v.as_bytes() == a.as_bytes())
        });
    let host_ok = pair.is_some() && (wifi.is_none() || current.is_some());
    let api_path = matches!(
        req.uri().path(),
        "/api/v2"
            | "/api/media/v1"
            | "/api/network/v1/test"
            | "/api/usage-count/v1"
            | auto_update::PATH
    );
    let update_preview = matches!(
        req.uri().path(),
        update_preview::PATH | update_preview::SUBMIT
    );
    let media_capabilities = req.uri().path() == "/api/media/capabilities";
    let legacy_path = req.uri().path() == "/v1/session" || req.uri().path() == "/compat/v1/read";
    let origin_ok = headers.get_all(header::ORIGIN).iter().count() == 1
        && headers
            .get(header::ORIGIN)
            .is_some_and(|v| pair.is_some_and(|(o, _)| v.as_bytes() == o.as_bytes()));
    drop(current);
    let content_type: &[u8] = if update_preview {
        b"application/octet-stream"
    } else {
        b"application/json"
    };
    let content_ok = headers.get_all(header::CONTENT_TYPE).iter().count() == 1
        && headers
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes() == content_type);
    let marker_ok = headers
        .get("x-rustsimhub-request")
        .is_some_and(|v| v.as_bytes() == b"2");
    let legacy_ok = app.legacy_compat
        && headers.get_all("x-rsh-legacy-compat").iter().count() == 1
        && headers
            .get("x-rsh-legacy-compat")
            .is_some_and(|v| v.as_bytes() == b"1")
        && (headers.get_all(header::ORIGIN).iter().count() == 0 || origin_ok)
        && content_ok
        && req.uri().query().is_none();
    let mut response = if !host_ok
        || ((api_path || update_preview)
            && (!origin_ok || !content_ok || !marker_ok || req.uri().query().is_some()))
        || (legacy_path && !legacy_ok)
        || (media_capabilities && req.uri().query().is_some())
    {
        denied(StatusCode::FORBIDDEN)
    } else {
        next.run(req).await
    };
    for (name,value) in [
        ("cache-control","no-store"), ("x-content-type-options","nosniff"),
        ("referrer-policy","no-referrer"), ("x-frame-options","DENY"),
        ("content-security-policy","default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"),
        ("permissions-policy","camera=(), microphone=(), geolocation=()"),
    ] { response.headers_mut().insert(name,HeaderValue::from_static(value)); }
    if app.media.is_some() {
        response.headers_mut().insert(
            "permissions-policy",
            HeaderValue::from_static("camera=(), microphone=(self), geolocation=()"),
        );
        response.headers_mut().insert("content-security-policy",HeaderValue::from_static("default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; media-src 'self' blob:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"));
    }
    response
}
fn legacy_error(status: StatusCode, code: &str) -> Response {
    (
        status,
        axum::Json(serde_json::json!({"code":code,"retryable":false,"adapter_required":true})),
    )
        .into_response()
}
fn one_header<'a>(headers: &'a axum::http::HeaderMap, name: &str, max: usize) -> Result<&'a str> {
    if headers.get_all(name).iter().count() != 1 {
        return Err("invalid legacy headers");
    }
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty() && v.len() <= max)
        .ok_or("invalid legacy headers")
}
async fn legacy_forward(
    app: &App,
    headers: &axum::http::HeaderMap,
    command: AuthCommand,
) -> Response {
    if !app.legacy_rate.lock().is_ok_and(|mut r| r.take()) {
        return legacy_error(StatusCode::TOO_MANY_REQUESTS, "legacy_busy");
    }
    let Ok(_permit) = app.legacy_limit.try_acquire() else {
        return legacy_error(StatusCode::SERVICE_UNAVAILABLE, "legacy_busy");
    };
    let id = match one_header(headers, "x-rsh-request-id", 128) {
        Ok(s) => s.to_owned(),
        Err(_) => return legacy_error(StatusCode::BAD_REQUEST, "invalid_request"),
    };
    let request = rustsimhub_wire::AuthRequest {
        protocol: AUTH_PROTOCOL,
        id: id.clone(),
        command,
    };
    let Ok(body) = serde_json::to_vec(&request) else {
        return legacy_error(StatusCode::BAD_REQUEST, "invalid_request");
    };
    if parse_auth_request(&body).is_err() {
        return legacy_error(StatusCode::BAD_REQUEST, "invalid_request");
    }
    let reply = match forward(app, &body, &id).await {
        Ok(v) => v,
        Err(_) => return legacy_error(StatusCode::SERVICE_UNAVAILABLE, "core_unavailable"),
    };
    let parsed: CoreResponse = match serde_json::from_slice(&reply) {
        Ok(v) => v,
        Err(_) => return legacy_error(StatusCode::SERVICE_UNAVAILABLE, "core_unavailable"),
    };
    if let Some(error) = parsed
        .result
        .get("error")
        .and_then(serde_json::Value::as_str)
    {
        return legacy_error(
            match error {
                "legacy_replay" => StatusCode::CONFLICT,
                "legacy_busy" => StatusCode::TOO_MANY_REQUESTS,
                "legacy_clock_not_ready" => StatusCode::SERVICE_UNAVAILABLE,
                _ => StatusCode::UNAUTHORIZED,
            },
            match error {
                "legacy_replay" => "legacy_replay",
                "legacy_busy" => "legacy_busy",
                "legacy_clock_not_ready" => "legacy_clock_not_ready",
                _ => "permission_denied",
            },
        );
    }
    (StatusCode::OK, axum::Json(parsed.result)).into_response()
}
async fn legacy_session(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    if !app.legacy_compat {
        return legacy_error(StatusCode::NOT_IMPLEMENTED, "legacy_disabled");
    }
    if headers.contains_key("x-nsh-pq-signature") || headers.contains_key("x-nsh-pq-algorithm") {
        return legacy_error(StatusCode::NOT_IMPLEMENTED, "pq_not_supported");
    }
    let fields = (|| -> Result<_> {
        Ok((
            one_header(&headers, "x-nsh-core-id", 128)?.to_owned(),
            one_header(&headers, "x-nsh-device-id", 64)?.to_owned(),
            one_header(&headers, "x-rsh-binding-epoch", 64)?.to_owned(),
            one_header(&headers, "x-nsh-timestamp", 64)?.to_owned(),
            one_header(&headers, "x-nsh-nonce", 128)?.to_owned(),
            one_header(&headers, "x-nsh-signature", 88)?.to_owned(),
            one_header(&headers, "x-rsh-device-proof", 88)?.to_owned(),
        ))
    })();
    let (core_id, device_id, binding_epoch, timestamp, nonce, signature, device_proof) =
        match fields {
            Ok(v) => v,
            Err(_) => return legacy_error(StatusCode::NOT_IMPLEMENTED, "device_binding_required"),
        };
    if body.len() > 8192 {
        return legacy_error(StatusCode::PAYLOAD_TOO_LARGE, "invalid_request");
    }
    legacy_forward(
        &app,
        &headers,
        AuthCommand::LegacySession {
            core_id,
            device_id,
            binding_epoch,
            timestamp,
            nonce,
            signature,
            device_proof,
            body: body.to_vec(),
        },
    )
    .await
}
fn hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
async fn legacy_read(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    if !app.legacy_compat {
        return legacy_error(StatusCode::NOT_IMPLEMENTED, "legacy_disabled");
    }
    let token = match one_header(&headers, "authorization", 72)
        .ok()
        .and_then(|s| s.strip_prefix("Bearer "))
    {
        Some(s) if s.len() == 64 => s.to_owned(),
        _ => return legacy_error(StatusCode::UNAUTHORIZED, "permission_denied"),
    };
    let query = match parse_legacy_query(&body) {
        Ok(v) => v,
        Err(_) => return legacy_error(StatusCode::BAD_REQUEST, "invalid_request"),
    };
    legacy_forward(
        &app,
        &headers,
        AuthCommand::LegacyRead {
            token,
            entity: query.entity,
            after: query.after,
            limit: query.limit,
            record_id: query.record_id,
        },
    )
    .await
}
async fn workspace_asset(axum::extract::Path(asset): axum::extract::Path<String>) -> Response {
    let (content_type, body) = match asset.as_str() {
        "app.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/app.js"),
        ),
        "api-client.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/api-client.js"),
        ),
        "network-controls.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/network-controls.js"),
        ),
        "wifi-profiles.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/wifi-profiles.js"),
        ),
        "sip-phones.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/sip-phones.js"),
        ),
        "contact-data.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/contact-data.js"),
        ),
        "contacts.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/contacts.js"),
        ),
        "desk-elements.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/desk-elements.js"),
        ),
        "inbox-search.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/inbox-search.js"),
        ),
        "styles/communications.css" => (
            "text/css; charset=utf-8",
            include_str!("web/workspace/styles/communications.css"),
        ),
        "compose-tools.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/compose-tools.js"),
        ),
        "styles/compose-tools.css" => (
            "text/css; charset=utf-8",
            include_str!("web/workspace/styles/compose-tools.css"),
        ),
        "call-library.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/call-library.js"),
        ),
        "styles/call-library.css" => (
            "text/css; charset=utf-8",
            include_str!("web/workspace/styles/call-library.css"),
        ),
        "link-check.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/link-check.js"),
        ),
        "styles/link-check.css" => (
            "text/css; charset=utf-8",
            include_str!("web/workspace/styles/link-check.css"),
        ),
        "feature-finder.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/feature-finder.js"),
        ),
        "device-badge.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/device-badge.js"),
        ),
        "device-health.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/device-health.js"),
        ),
        "call-recorder.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/call-recorder.js"),
        ),
        "record-actions.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/record-actions.js"),
        ),
        "history.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/history.js"),
        ),
        "integration.js" => (
            "text/javascript; charset=utf-8",
            include_str!("web/workspace/integration.js"),
        ),
        "styles.css" => (
            "text/css; charset=utf-8",
            include_str!("web/workspace/styles.css"),
        ),
        "styles/pages.css" => (
            "text/css; charset=utf-8",
            include_str!("web/workspace/styles/pages.css"),
        ),
        "styles/responsive.css" => (
            "text/css; charset=utf-8",
            include_str!("web/workspace/styles/responsive.css"),
        ),
        "styles/device.css" => (
            "text/css; charset=utf-8",
            include_str!("web/workspace/styles/device.css"),
        ),
        "styles/themes.css" => (
            "text/css; charset=utf-8",
            include_str!("web/workspace/styles/themes.css"),
        ),
        "styles/refinements.css" => (
            "text/css; charset=utf-8",
            include_str!("web/workspace/styles/refinements.css"),
        ),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    ([(header::CONTENT_TYPE, content_type)], body).into_response()
}

fn router(app: App) -> Router {
    Router::new()
        .route(
            "/",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    include_str!("web/workspace/index.html"),
                )
            }),
        )
        .route("/workspace/{*asset}", get(workspace_asset))
        .route(
            "/classic",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                    include_str!("web/index.html"),
                )
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/app.js"),
                )
            }),
        )
        .route(
            "/bluetooth.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/bluetooth.js"),
                )
            }),
        )
        .route(
            "/data-roaming.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/data-roaming.js"),
                )
            }),
        )
        .route(
            "/usb-share.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/usb-share.js"),
                )
            }),
        )
        .route(
            "/session.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/session.js"),
                )
            }),
        )
        .route(
            "/forwarding.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/forwarding.js"),
                )
            }),
        )
        .route(
            "/phone.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/phone.js"),
                )
            }),
        )
        .route(
            "/sms-management.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/sms-management.js"),
                )
            }),
        )
        .route(
            "/event-sync.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/event-sync.js"),
                )
            }),
        )
        .route(
            "/indicator.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/indicator.js"),
                )
            }),
        )
        .route(
            "/clients.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/clients.js"),
                )
            }),
        )
        .route(
            "/network.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/network.js"),
                )
            }),
        )
        .route(
            "/proof.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/proof.js"),
                )
            }),
        )
        .route(
            "/media.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/media.js"),
                )
            }),
        )
        .route(
            "/call-test.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/call-test.js"),
                )
            }),
        )
        .route(
            "/password.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/password.js"),
                )
            }),
        )
        .route(
            "/ap-wifi.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/ap-wifi.js"),
                )
            }),
        )
        .route(
            "/test-center.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/test-center.js"),
                )
            }),
        )
        .route(
            "/operation-receipt.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/operation-receipt.js"),
                )
            }),
        )
        .route(
            "/configuration-state.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/configuration-state.js"),
                )
            }),
        )
        .route(
            "/diagnostics.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/diagnostics.js"),
                )
            }),
        )
        .route(
            "/nkn-status.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/nkn-status.js"),
                )
            }),
        )
        .route(
            "/nkn-product.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/nkn-product.js"),
                )
            }),
        )
        .route(
            "/usage-stats.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/usage-stats.js"),
                )
            }),
        )
        .route(
            "/nas-bridge.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/nas-bridge.js"),
                )
            }),
        )
        .route(
            "/console.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/console.js"),
                )
            }),
        )
        .route(
            "/console.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("web/console.css"),
                )
            }),
        )
        .route(
            "/style.css",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
                    include_str!("web/style.css"),
                )
            }),
        )
        .route("/api/v2", post(api))
        .route(
            "/update-package.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/update-package.js"),
                )
            }),
        )
        .route(
            "/auto-update.js",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
                    include_str!("web/auto-update.js"),
                )
            }),
        )
        .route(auto_update::PATH, auto_update::route())
        .route(update_preview::PATH, post(update_preview::api))
        .route(update_preview::SUBMIT, post(update_preview::submit))
        .route("/api/network/v1/test", post(network_test::api))
        .route("/api/usage-count/v1", post(usage_count::api))
        .route("/api/media/v1", post(media::api))
        .route("/api/media/capabilities", get(media::capabilities))
        .route("/v1/session", post(legacy_session))
        .route("/compat/v1/read", post(legacy_read))
        .fallback(|State(app): State<App>, req: Request| async move {
            if app.legacy_compat && req.uri().path().starts_with("/v1/") {
                legacy_error(
                    StatusCode::NOT_IMPLEMENTED,
                    "legacy_operation_not_supported",
                )
            } else {
                StatusCode::NOT_FOUND.into_response()
            }
        })
        .layer(DefaultBodyLimit::max(MAX_FRAME))
        .layer(middleware::from_fn_with_state(app.clone(), boundary))
        .with_state(app)
}
fn create_tls(dir: &Path, names: &[String]) -> Result<String> {
    if names.is_empty()
        || names.len() > 3
        || names.iter().any(|hostname| {
            hostname.is_empty()
                || hostname.len() > 253
                || hostname
                    .bytes()
                    .any(|b| !(b.is_ascii_alphanumeric() || b".:-".contains(&b)))
        })
    {
        return Err("invalid TLS name");
    }
    std::fs::create_dir(dir).map_err(|_| "new private TLS directory required")?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|_| "private TLS directory unavailable")?;
    let key =
        rcgen::generate_simple_self_signed(names.to_vec()).map_err(|_| "TLS generation failed")?;
    rustsimhub_auth::write_private_new(dir.join("cert.der").as_path(), key.cert.der())
        .map_err(|_| "TLS write failed")?;
    rustsimhub_auth::write_private_new(dir.join("cert.pem").as_path(), key.cert.pem().as_bytes())
        .map_err(|_| "TLS write failed")?;
    rustsimhub_auth::write_private_new(
        dir.join("key.der").as_path(),
        &key.signing_key.serialize_der(),
    )
    .map_err(|_| "TLS write failed")?;
    let digest = Sha256::digest(key.cert.der());
    let pin = digest
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    Ok(pin)
}
fn init_tls(dir: &Path, hostname: &str) -> Result<()> {
    let pin = create_tls(dir, &[hostname.to_owned()])?;
    println!(
        "{}",
        serde_json::json!({"tls_created":true,"certificate_sha256":pin,"self_signed":true})
    );
    Ok(())
}
fn tls(dir: &Path) -> Result<TlsAcceptor> {
    let cert = rustsimhub_auth::read_private(&dir.join("cert.der"), 8192)
        .map_err(|_| "private TLS certificate unavailable")?;
    let key = rustsimhub_auth::read_private(&dir.join("key.der"), 8192)
        .map_err(|_| "private TLS key unavailable")?;
    let config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert.to_vec())],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.to_vec())),
        )
        .map_err(|_| "TLS configuration failed")?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}
pub fn run(args: Vec<String>) -> Result<()> {
    if args == ["--check-setup-http"] {
        return Ok(());
    }
    if let [command, directory] = args.as_slice() {
        if command == "--prepare-setup-local" {
            // The fixed device name is optional: older installations keep the IP origin only.
            let name = match std::fs::read_to_string("/etc/rustsimhub/device-name") {
                Ok(v) => Some(v.trim().to_owned()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => return Err("device name unavailable"),
            };
            println!(
                "{}",
                installation::prepare_setup(Path::new(directory), name.as_deref())?
            );
            return Ok(());
        }
    }
    if args == ["--build-info"] {
        println!(
            "{}",
            serde_json::json!({"component":"edge","target_arch":std::env::consts::ARCH,"development_fixtures":false,"source_archive_sha256":rustsimhub_wire::build_source_sha256(),"local_installation_preparation_supported":true,"media_installation_preparation_supported":true,"setup_ap_installation_contract":rustsimhub_wire::setup_ap_installation_contract()})
        );
        return Ok(());
    }
    if let [command, rest @ ..] = args.as_slice() {
        if command == "--prepare-local-media" || command == "--check-local-media" {
            let preparing = command == "--prepare-local-media";
            let required = if preparing { 3 } else { 2 };
            if rest.len() < required || rest.len() > required + 3 {
                return Err("invalid media installation arguments");
            }
            let offset = usize::from(preparing);
            let listen = rest[offset]
                .parse()
                .map_err(|_| "invalid local listen address")?;
            // NAME may be "primary,alias": the alias becomes one additional origin.
            let mut names = rest[offset + 1].split(',');
            let name = names.next().unwrap_or_default();
            let alias: Vec<String> = names.map(str::to_owned).collect();
            if alias.len() > 1 {
                return Err("at most one alias");
            }
            let additional = rest[required..]
                .iter()
                .map(|s| s.parse().map_err(|_| "invalid additional address"))
                .collect::<Result<Vec<std::net::IpAddr>>>()?;
            let result = if preparing {
                installation::prepare_profile(
                    Path::new(&rest[0]),
                    listen,
                    name,
                    Some(&additional),
                    &alias,
                )?
            } else {
                installation::check_media(listen, name, &additional, &alias)?
            };
            println!("{result}");
            return Ok(());
        }
    }
    if let [command, directory, listen, name, alias @ ..] = args.as_slice() {
        if command == "--prepare-local" && alias.len() <= 1 {
            let listen = listen.parse().map_err(|_| "invalid local listen address")?;
            println!(
                "{}",
                installation::prepare(Path::new(directory), listen, name, alias)?
            );
            return Ok(());
        }
    }
    if let [command, dir, name, alias @ ..] = args.as_slice() {
        if command == "--check-local" && alias.len() <= 1 {
            println!(
                "{}",
                installation::check(
                    dir.parse().map_err(|_| "invalid local listen address")?,
                    name,
                    alias
                )?
            );
            return Ok(());
        }
    }
    if let [command, dir, name] = args.as_slice() {
        if command == "--init-tls" {
            return init_tls(Path::new(dir), name);
        }
    }
    let [command, path] = args.as_slice() else {
        return Err("usage: --init-tls NEW_DIR DNS_NAME | --serve PRIVATE_CONFIG | --serve-setup-http PRIVATE_CONFIG");
    };
    if command != "--serve" && command != "--serve-setup-http" {
        return Err("invalid mode");
    }
    let config: Config = serde_json::from_slice(
        &rustsimhub_auth::read_private(Path::new(path), 4096)
            .map_err(|_| "private config required")?,
    )
    .map_err(|_| "invalid config")?;
    let origins: Arc<[(Box<str>, Box<str>)]> = config
        .origins()?
        .into_iter()
        .map(|(o, a)| (o.into_boxed_str(), a.into_boxed_str()))
        .collect();
    if command == "--serve-setup-http" {
        return usb_setup::run(config, origins);
    }
    let _media_owner = if config.media_worker_socket.is_some() {
        Some(
            rustsimhub_auth::lock_private_directory(&config.tls_directory)
                .map_err(|_| "media Edge instance already owns TLS directory")?,
        )
    } else {
        None
    };
    let acceptor = tls(&config.tls_directory)?;
    socket_safe(&config.core_socket, config.core_uid)?;
    let mut configured_addresses = vec![config.listen];
    configured_addresses.extend(
        config
            .additional_listen_ips
            .iter()
            .map(|ip| SocketAddr::new(*ip, config.listen.port())),
    );
    let follow_local = config.captive_listen.is_none() && listeners::daily(&origins[0].1);
    let origins = if follow_local {
        listeners::fixed_origins(&origins)
    } else {
        origins
    };
    let port = config.listen.port();
    let wifi = move || {
        if follow_local {
            addresses::wlan0()
        } else {
            Vec::new()
        }
    };
    let wanted = move |configured: &[SocketAddr]| {
        addresses::followed(configured, port, follow_local, &wifi())
    };
    let captive_listen = config.captive_listen;
    if captive_listen.is_some_and(|a| a != captive::LISTEN) {
        return Err("invalid captive listener");
    }
    let media = config
        .media_worker_socket
        .map(|p| Arc::new(media::Bridge::new(p)));
    let app = App {
        origins,
        socket: Arc::new(config.core_socket),
        uid: config.core_uid,
        limit: Arc::new(Semaphore::new(8)),
        rate: Arc::new(Mutex::new(ApiRate::new())),
        legacy_compat: config.legacy_compat,
        legacy_rate: Arc::new(Mutex::new(Rate {
            since: Instant::now(),
            remaining: 120,
        })),
        legacy_limit: Arc::new(Semaphore::new(2)),
        updates: (media.is_some() && captive_listen.is_none()).then(Arc::default),
        media,
        nas_bluetooth: false,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "runtime unavailable")?;
    runtime.block_on(async {
        let mut listening = listeners::Listeners::default();
        listening.refresh(&configured_addresses, port, follow_local, &wifi()).await?;
        if let Some(bridge)=&app.media {bridge.takeover().await?;}
        // The signed Edge variant adds a root-only local transport while
        // keeping the existing unit/config usable by both active and fallback groups.
        if cfg!(feature = "airsim-voble") && app.media.is_some() && captive_listen.is_none() {
            if let Err(error) = airsim::serve_voble(&app) {
                eprintln!("{error}");
            }
        }
        if let Some(addr)=captive_listen {tokio::spawn(captive::serve(addr,app.clone()));}
        // AirSIM's local protocol is bound only on the non-loopback addresses the HTTPS page
        // itself follows (configured, wlan0, usb0): never the wildcard, so never cellular.
        {let configured=configured_addresses.clone();
         tokio::spawn(airsim::serve(app.clone(),move || wanted(&configured).iter().map(|a|a.ip()).collect()));}
        if app.media.is_some() && captive_listen.is_none() {
            tokio::spawn(sip::serve(app.clone()));
            let configured = configured_addresses.clone();
            tokio::spawn(auto_update::run(app.clone()));
            tokio::spawn(nas_transport::serve(app.clone(), acceptor.clone(), move || wanted(&configured).iter().map(|a|a.ip()).collect()));
        }
        let mut retry_bind=tokio::time::interval(Duration::from_secs(5));retry_bind.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let slots=Arc::new(Semaphore::new(24)); let mut tasks=JoinSet::new();
        let mut term=tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).map_err(|_|"signal unavailable")?;
        let mut interrupt=tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()).map_err(|_|"signal unavailable")?;
        let routes=router(app.clone());
        let mut reaper=tokio::time::interval(Duration::from_millis(500));reaper.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        println!("edge ready: https only; bounded connections; core authority required");
        let served=async {
        loop {
            tokio::select! {
                biased;
                _=term.recv()=>break,
                _=interrupt.recv()=>break,
                _=tasks.join_next(),if !tasks.is_empty()=>{},
                _=reaper.tick(),if app.media.is_some()=>{if let Some(bridge)=&app.media {bridge.reap().await;}},
                _=retry_bind.tick()=>{
                    listening.refresh(&configured_addresses, port, follow_local, &wifi()).await?;
                },
                incoming=listening.accept()=>{
                    let (stream,peer,wifi)=incoming.map_err(|_|"listener failed")?;
                    let local=stream.local_addr().map_err(|_|"listener address unavailable")?;
                    let Ok(slot)=slots.clone().try_acquire_owned() else {continue;};
                    let acceptor=acceptor.clone();
                    let mut service=routes.clone().layer(axum::Extension(media::Connection{peer:peer.ip(),local:local.ip()}));
                    if let Some(lease) = wifi {
                        service = service.layer(axum::Extension(lease));
                    }
                    let service=TowerToHyperService::new(service);
                    tasks.spawn(async move {
                        let _slot=slot;
                        let Ok(Ok(stream))=timeout(Duration::from_secs(3),acceptor.accept(stream)).await else {return;};
                        let mut http=hyper::server::conn::http1::Builder::new();
                        http.timer(TokioTimer::new()).header_read_timeout(Duration::from_secs(3)).max_headers(32).max_buf_size(16_384);
                        let _=timeout(Duration::from_secs(90),http.serve_connection(TokioIo::new(stream),service)).await;
                    });
                }
            }
        }
        Ok::<(),&'static str>(())
        }.await;
        // No submitted core mutation is retried. Core durable operations resolve uncertainty.
        drop(listening);
        tasks.abort_all();while tasks.join_next().await.is_some() {}
        if let Some(bridge)=&app.media {bridge.takeover().await?;}
        served
    })
}

#[cfg(test)]
mod tests;
