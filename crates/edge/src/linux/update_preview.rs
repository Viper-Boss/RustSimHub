// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use axum::{
    body::{Body, HttpBody},
    http::HeaderMap,
};
use rustsimhub_update::{bundle, store::read_root_release_key, verify_selected, Manifest, BOARD};
use std::{future::poll_fn, pin::Pin};

pub(super) const PATH: &str = "/api/update/v1/preview";
pub(super) const SUBMIT: &str = "/api/update/v1/submit";
pub(super) const SELECTED: &str = "/opt/rustsimhub/selected";
static UPLOAD: Semaphore = Semaphore::const_new(1);

/// What a package has to match on this device.
#[derive(Clone, Copy)]
pub(super) struct Trust {
    pub key: [u8; 32],
    pub board: &'static str,
}

/// The signed manifest of the running application, its signature and board.
pub(super) fn selected(
    directory: &Path,
    key: &[u8; 32],
) -> Option<(Vec<u8>, Vec<u8>, Manifest, &'static str)> {
    use std::io::Read;
    let read = |name: &str, limit: usize| {
        let mut bytes = Vec::new();
        let file = std::fs::File::open(directory.join(name)).ok()?;
        file.take(limit as u64 + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() <= limit).then_some(bytes)
    };
    let manifest = read("manifest.json", rustsimhub_update::MAX_MANIFEST)?;
    let signature = read("manifest.sig", 64)?;
    let (parsed, board) = verify_selected(&manifest, &signature, key).ok()?;
    Some((manifest, signature, parsed, board))
}

/// Every board runs the same Edge program, so the compiled board is only a
/// fallback for development installations. The updater checks again.
pub(super) fn device_trust() -> std::result::Result<Trust, rustsimhub_update::Error> {
    let key = read_root_release_key()?;
    let board = selected(Path::new(SELECTED), &key).map_or(BOARD, |found| found.3);
    Ok(Trust { key, board })
}

pub(super) fn bearer(headers: &HeaderMap) -> Option<&str> {
    let token = one_header(headers, "authorization", 71)
        .ok()?
        .strip_prefix("Bearer ")?;
    (token.len() == 64
        && token
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    .then_some(token)
}

pub(super) async fn authorize(app: &App, token: &str) -> std::result::Result<(), StatusCode> {
    let _permit = app
        .limit
        .try_acquire()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let request = rustsimhub_wire::AuthRequest {
        protocol: AUTH_PROTOCOL,
        id: "update-preview".to_owned(),
        command: AuthCommand::AuthorizeUpdatePreview {
            token: token.into(),
        },
    };
    let body = serde_json::to_vec(&request).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let reply = forward(app, &body, &request.id)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let reply: CoreResponse =
        serde_json::from_slice(&reply).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if reply.result == serde_json::json!({"update_preview_authorized":true}) {
        Ok(())
    } else if reply.result["error"] == "busy" {
        Err(StatusCode::SERVICE_UNAVAILABLE)
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

pub(super) async fn api(State(app): State<App>, request: Request) -> Response {
    preview(&app, request, device_trust).await
}

async fn read_upload(mut body: Body) -> std::result::Result<Vec<u8>, StatusCode> {
    let size = body.size_hint();
    if size.lower() > bundle::MAX_BUNDLE as u64 {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    // One buffer avoids retaining a body of chunks alongside a coalesced copy.
    let mut bytes = Vec::with_capacity(size.exact().unwrap_or(bundle::MAX_BUNDLE as u64) as usize);
    while let Some(frame) = poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
        let chunk = frame
            .map_err(|_| StatusCode::BAD_REQUEST)?
            .into_data()
            .map_err(|_| StatusCode::BAD_REQUEST)?;
        if chunk.len() > bundle::MAX_BUNDLE - bytes.len() {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn preview(
    app: &App,
    request: Request,
    trust: impl FnOnce() -> std::result::Result<Trust, rustsimhub_update::Error> + Send + 'static,
) -> Response {
    let (parts, body) = request.into_parts();
    let Some(token) = bearer(&parts.headers) else {
        return denied(StatusCode::UNAUTHORIZED);
    };
    if !app.rate.lock().is_ok_and(|mut rate| rate.take()) {
        return denied(StatusCode::TOO_MANY_REQUESTS);
    }
    let Ok(permit) = UPLOAD.try_acquire() else {
        return denied(StatusCode::TOO_MANY_REQUESTS);
    };
    if let Err(status) = authorize(app, token).await {
        return denied(status);
    }
    let body = match timeout(Duration::from_secs(45), read_upload(body)).await {
        Ok(Ok(body)) => body,
        Ok(Err(status)) => return denied(status),
        Err(_) => return denied(StatusCode::REQUEST_TIMEOUT),
    };
    let verified = tokio::task::spawn_blocking(move || {
        // Hold the permit even if the client closes during verification.
        let _permit = permit;
        trust().map(|key| bundle::preview_for(key.board, &body, &key.key))
    })
    .await;
    match verified {
        Ok(Ok(Ok(value))) => match authorize(app, token).await {
            Ok(()) => axum::Json(value).into_response(),
            Err(status) => denied(status),
        },
        Ok(Ok(Err(_))) => denied(StatusCode::UNPROCESSABLE_ENTITY),
        _ => denied(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
pub(super) mod tests;

fn core_error(error: &serde_json::Value) -> StatusCode {
    match error.as_str() {
        Some("denied" | "reauth_required") => StatusCode::FORBIDDEN,
        Some("update_pending") => StatusCode::CONFLICT,
        Some("insufficient_upload_space") => StatusCode::INSUFFICIENT_STORAGE,
        Some("invalid_update" | "incomplete_upload") => StatusCode::BAD_REQUEST,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

async fn update_call(
    app: &App,
    command: AuthCommand,
    body: Option<&[u8]>,
) -> std::result::Result<serde_json::Value, StatusCode> {
    let _permit = app
        .limit
        .try_acquire()
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let request = rustsimhub_wire::AuthRequest {
        protocol: AUTH_PROTOCOL,
        id: "update-upload".into(),
        command,
    };
    let bytes = serde_json::to_vec(&request).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let reply = forward_body(app, &bytes, &request.id, body)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let reply: CoreResponse =
        serde_json::from_slice(&reply).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if let Some(error) = reply.result.get("error") {
        return Err(core_error(error));
    }
    Ok(reply.result)
}

pub(super) async fn submit(State(app): State<App>, request: Request) -> Response {
    submit_inner(&app, request, device_trust).await
}

async fn submit_inner(
    app: &App,
    request: Request,
    trust: impl FnOnce() -> std::result::Result<Trust, rustsimhub_update::Error> + Send + 'static,
) -> Response {
    let (parts, body) = request.into_parts();
    let Some(token) = bearer(&parts.headers) else {
        return denied(StatusCode::UNAUTHORIZED);
    };
    let request_id = one_header(&parts.headers, "x-rustsimhub-update-request", 36).ok();
    let manifest = one_header(&parts.headers, "x-rustsimhub-update-manifest", 64).ok();
    let (Some(request_id), Some(manifest)) = (request_id, manifest) else {
        return denied(StatusCode::BAD_REQUEST);
    };
    // Validate header shape before either invoking Core or reading the body.
    if !rustsimhub_wire::UpdateUpload::valid_reference(request_id, manifest) {
        return denied(StatusCode::BAD_REQUEST);
    }
    if !app.rate.lock().is_ok_and(|mut rate| rate.take()) {
        return denied(StatusCode::TOO_MANY_REQUESTS);
    }
    let Ok(permit) = UPLOAD.try_acquire() else {
        return denied(StatusCode::TOO_MANY_REQUESTS);
    };
    if let Err(status) = admissible(app, token, request_id).await {
        return denied(status);
    }
    let body = match timeout(Duration::from_secs(45), read_upload(body)).await {
        Ok(Ok(body)) => body,
        Ok(Err(status)) => return denied(status),
        Err(_) => return denied(StatusCode::REQUEST_TIMEOUT),
    };
    deliver(
        app,
        token,
        (request_id, manifest),
        move || Ok(body),
        permit,
        trust,
    )
    .await
}

/// Install a package that this device already downloaded. Everything after
/// reading the bytes is the same as for an upload from the browser.
pub(super) async fn submit_cached(
    app: &App,
    token: &str,
    reference: (&str, &str),
    read: impl FnOnce() -> std::io::Result<Vec<u8>> + Send + 'static,
    trust: impl FnOnce() -> std::result::Result<Trust, rustsimhub_update::Error> + Send + 'static,
) -> Response {
    let Ok(permit) = UPLOAD.try_acquire() else {
        return denied(StatusCode::TOO_MANY_REQUESTS);
    };
    if let Err(status) = admissible(app, token, reference.0).await {
        return denied(status);
    }
    deliver(app, token, reference, read, permit, trust).await
}

async fn admissible(
    app: &App,
    token: &str,
    request_id: &str,
) -> std::result::Result<(), StatusCode> {
    match update_call(
        app,
        AuthCommand::UpdateUploadStatus {
            token: token.into(),
        },
        None,
    )
    .await
    {
        Ok(status)
            if status["available"] == true
                && status["can_submit"] == true
                && (status["receipt"].is_null()
                    || matches!(
                        status["receipt"]["phase"].as_str(),
                        Some("confirmed" | "restored")
                    )
                    || status["receipt"]["request_id"] == request_id) =>
        {
            Ok(())
        }
        Ok(status) if status["available"] == true && !status["receipt"].is_null() => {
            Err(StatusCode::CONFLICT)
        }
        Ok(_) => Err(StatusCode::FORBIDDEN),
        Err(status) => Err(status),
    }
}

async fn deliver(
    app: &App,
    token: &str,
    (request_id, manifest): (&str, &str),
    read: impl FnOnce() -> std::io::Result<Vec<u8>> + Send + 'static,
    permit: tokio::sync::SemaphorePermit<'static>,
    trust: impl FnOnce() -> std::result::Result<Trust, rustsimhub_update::Error> + Send + 'static,
) -> Response {
    let verified = tokio::task::spawn_blocking(move || {
        let body = read().map_err(|_| StatusCode::GONE)?;
        let key = trust().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        let signed = bundle::preview_for(key.board, &body, &key.key)
            .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
        let digest = format!("{:x}", Sha256::digest(&body));
        Ok::<_, StatusCode>((body, permit, signed, digest))
    })
    .await;
    let (body, guard, signed, digest) = match verified {
        Ok(Ok(value)) => value,
        Ok(Err(status)) => return denied(status),
        Err(_) => return denied(StatusCode::SERVICE_UNAVAILABLE),
    };
    if signed.manifest_sha256 != manifest {
        return denied(StatusCode::CONFLICT);
    }
    let upload = rustsimhub_wire::UpdateUpload {
        request_id: request_id.into(),
        manifest_sha256: manifest.into(),
        bundle_sha256: digest,
        epoch: signed.epoch,
        length: body.len() as u32,
    };
    let reply = update_call(
        app,
        AuthCommand::SubmitUpdateUpload {
            token: token.into(),
            upload: upload.clone(),
        },
        Some(&body),
    )
    .await;
    drop(guard);
    match reply {
        Ok(value)
            if value["state"] == "received"
                && value["request_id"] == upload.request_id
                && value["manifest_sha256"] == upload.manifest_sha256
                && value["epoch"] == upload.epoch =>
        {
            (StatusCode::ACCEPTED, axum::Json(value)).into_response()
        }
        Ok(_) => denied(StatusCode::SERVICE_UNAVAILABLE),
        Err(status) => denied(status),
    }
}
