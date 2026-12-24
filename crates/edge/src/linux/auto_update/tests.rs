// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use axum::http::HeaderMap;
use rustsimhub_bt::bencode::{dict, Value};
use rustsimhub_update::BOARD;
use tokio::net::UnixListener;

const TAG: &str = "airsim-1";

fn name(epoch: u64) -> String {
    format!("rustsimhub-{BOARD}-{epoch}.rshapp")
}

fn asset(tag: &str, name: &str, size: u64) -> serde_json::Value {
    serde_json::json!({"name":name,"size":size,"digest":format!("sha256:{}", "ab".repeat(32)),
        "browser_download_url":format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{name}")})
}

#[test]
fn github_offers_only_exact_packages_for_this_board() {
    let other = if BOARD == "ufi001c" {
        "ufi003-v02"
    } else {
        "ufi001c"
    };
    let mut elsewhere = asset(TAG, &name(214), 10);
    elsewhere["browser_download_url"] = "https://example.com/x.rshapp".into();
    let list = serde_json::json!([
        {"tag_name":"draft","draft":true,"prerelease":false,"assets":[asset("draft", &name(300), 10)]},
        {"tag_name":TAG,"draft":false,"prerelease":true,"extra":1,"assets":[
            asset(TAG, &name(210), 1000), asset(TAG, FEED, 400), elsewhere,
            asset(TAG, &format!("rustsimhub-{other}-211.rshapp"), 10),
            asset(TAG, &name(212), 1 << 30), asset(TAG, "TEST-ONLY-x.rshapp", 10),
            asset(TAG, &format!("rustsimhub-{BOARD}-0213.rshapp"), 10)]},
        {"tag_name":"stable-1","draft":false,"prerelease":false,"assets":[asset("stable-1", &name(209), 1000)]}
    ]);
    let (found, feeds) = from_github(&serde_json::to_vec(&list).unwrap(), BOARD).unwrap();
    assert_eq!(
        found.iter().map(|r| r.epoch).collect::<Vec<_>>(),
        [210, 209]
    );
    assert_eq!(found[0].sha256, Some([0xab; 32]));
    assert_eq!((feeds.len(), feeds[0].0), (1, true));
    assert_eq!(choose(found.clone(), 200, false).unwrap().epoch, 209);
    assert_eq!(choose(found.clone(), 200, true).unwrap().epoch, 210);
    assert_eq!(choose(found.clone(), 209, false), None);
    assert_eq!(choose(found, 210, true), None);
    assert!(from_github(b"{}", BOARD).is_none());
}

#[test]
fn feeds_describe_a_package_and_stay_in_their_channel() {
    let feed = |channel: &str, preview: i64| Item {
        key: [0; 32],
        channel: channel.into(),
        seq: 1,
        signature: [0; 64],
        value: Value::from(dict([
            (
                "f",
                Value::List(vec![dict([
                    ("h", [1; 20].as_slice().into()),
                    ("l", 1000.into()),
                    ("n", name(210).as_str().into()),
                    ("s", [2; 32].as_slice().into()),
                ])
                .into()]),
            ),
            ("p", preview.into()),
            ("t", TAG.into()),
        ]))
        .encode(),
    };
    let release = from_feed(&feed("rustsimhub/beta", 1), BOARD).unwrap();
    assert_eq!((release.epoch, release.preview), (210, true));
    assert_eq!(release.torrent, Some([1; 20]));
    assert_eq!(from_feed(&feed("rustsimhub/stable", 1), BOARD), None);
    assert_eq!(from_feed(&feed("rustsimhub/beta", 0), BOARD), None);
    // The signed entry wins over the plain list for the same version.
    let mut listed = release.clone();
    listed.torrent = None;
    assert_eq!(
        choose(vec![release.clone(), listed], 1, true),
        Some(release)
    );
}

#[test]
fn the_release_tool_writes_feeds_this_device_reads() {
    // Written by tools/product-release/test_update_feed.py with a public test key.
    let text = include_str!("../../../../../tools/product-release/fixtures/update-feed.hex");
    let bytes: Vec<u8> = text
        .trim()
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect();
    let (_, key) = update_preview::tests::fixture();
    let item = Item::parse(&bytes, &key, "rustsimhub/beta").unwrap();
    let release = from_feed(&item, BOARD).unwrap();
    assert_eq!((release.epoch, release.tag.as_str()), (210, "test-210"));
    for board in rustsimhub_update::BOARDS {
        let name = from_feed(&item, board).unwrap().name;
        assert_eq!(name, format!("rustsimhub-{board}-210.rshapp"));
    }
    assert!(Item::parse(&bytes, &key, "rustsimhub/stable").is_none());
    assert!(Item::parse(&bytes, &[9; 32], "rustsimhub/beta").is_none());
}

fn release_for(bytes: &[u8], epoch: u64) -> Release {
    Release {
        epoch,
        tag: TAG.into(),
        preview: false,
        name: name(epoch),
        length: bytes.len() as u64,
        sha256: None,
        url: None,
        torrent: None,
    }
}

fn file(bytes: &[u8]) -> File {
    let file = tempfile::tempfile().unwrap();
    file.write_all_at(bytes, 0).unwrap();
    file
}

#[test]
fn only_the_signed_bytes_of_the_expected_version_are_accepted() {
    let (bytes, key) = update_preview::tests::fixture();
    let check = |release: &Release, bytes: &[u8], key: [u8; 32]| {
        verify(release, file(bytes), move || {
            Ok(Trust { key, board: BOARD })
        })
        .map(|v| v.preview.epoch)
    };
    let release = release_for(&bytes, 120);
    assert_eq!(check(&release, &bytes, key), Ok(120));
    assert_eq!(check(&release, &bytes, [9; 32]), Err("signature"));
    let mut changed = bytes.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert_eq!(check(&release, &changed, key), Err("signature"));
    assert_eq!(
        check(&release_for(&bytes, 121), &bytes, key),
        Err("signature")
    );
    let mut other = release;
    other.sha256 = Some([0; 32]);
    assert_eq!(check(&other, &bytes, key), Err("signature"));
}

#[test]
fn installed_identity_uses_only_the_signed_manifest() {
    let (bytes, key) = update_preview::tests::fixture();
    let signed = bundle::verify_for_admission(&bytes, &key, 6, 0).unwrap();
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("manifest.json"), signed.manifest).unwrap();
    std::fs::write(dir.path().join("manifest.sig"), signed.signature).unwrap();
    let found = installed(dir.path(), &key).unwrap();
    assert_eq!((found.epoch, found.board), (120, BOARD));
    assert!(installed(dir.path(), &[9; 32]).is_none());
}

fn headers(token: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let value = format!("Bearer {token}").parse().unwrap();
    headers.insert(header::AUTHORIZATION, value);
    headers
}

/// Answers a scripted sequence of Core requests and returns what was asked.
async fn core(
    socket: &UnixListener,
    replies: Vec<serde_json::Value>,
) -> Vec<(serde_json::Value, Vec<u8>)> {
    let mut asked = Vec::new();
    for result in replies {
        let (mut stream, _) = socket.accept().await.unwrap();
        let len = stream.read_u32().await.unwrap() as usize;
        let mut body = vec![0; len];
        stream.read_exact(&mut body).await.unwrap();
        let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let mut payload = Vec::new();
        if request["command"]["op"] == "submit_update_upload" {
            stream.read_to_end(&mut payload).await.unwrap();
        }
        let bytes = serde_json::to_vec(&CoreResponse {
            protocol: AUTH_PROTOCOL,
            id: request["id"].as_str().unwrap().into(),
            result,
        })
        .unwrap();
        stream.write_u32(bytes.len() as u32).await.unwrap();
        stream.write_all(&bytes).await.unwrap();
        asked.push((request["command"].clone(), payload));
    }
    asked
}

#[tokio::test]
async fn owner_requests_are_authorized_and_install_exactly_the_verified_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.sock");
    let socket = UnixListener::bind(&path).unwrap();
    let mut app = super::super::tests::app(path);
    app.updates = Some(Arc::default());
    let updates = app.updates.clone().unwrap();
    let token = "a".repeat(64);
    let yes = serde_json::json!({"update_preview_authorized":true});
    let no = serde_json::json!({"error":"denied"});
    let (bytes, key) = update_preview::tests::fixture();
    let call = async |headers: HeaderMap, body: serde_json::Value| {
        let action = serde_json::from_value(body).ok();
        owner_request(&app, &headers, action, move || {
            Ok(Trust { key, board: BOARD })
        })
        .await
    };
    let status = serde_json::json!({"action":"status"});

    // Refused before Core is asked.
    let reply = call(HeaderMap::new(), status.clone()).await;
    assert_eq!(reply.status(), StatusCode::UNAUTHORIZED);
    for bad in [
        serde_json::json!({"action":"other"}),
        serde_json::json!({"action":"settings"}),
        serde_json::json!({"action":"status","x":1}),
    ] {
        let reply = call(headers(&token), bad).await;
        assert_eq!(reply.status(), StatusCode::BAD_REQUEST);
    }
    let settings = serde_json::json!({"auto":false,"beta":true,"p2p":false});
    let change = serde_json::json!({"action":"settings","settings":settings});
    for body in [
        &status,
        &serde_json::json!({"action":"check","download":true}),
        &change,
    ] {
        let (reply, _) = tokio::join!(
            call(headers(&token), body.clone()),
            core(&socket, vec![no.clone()])
        );
        assert_eq!(reply.status(), StatusCode::FORBIDDEN);
    }
    assert!(lock(&updates.request).is_none() && updates.snapshot().settings.is_none());

    // Core decides about a change of settings too.
    let (reply, _) = tokio::join!(
        call(headers(&token), change.clone()),
        core(&socket, vec![yes.clone(), no.clone()])
    );
    assert_eq!(reply.status(), StatusCode::FORBIDDEN);
    assert!(updates.snapshot().settings.is_none());
    let saved = serde_json::json!({"update_preferences":settings});
    let (reply, asked) = tokio::join!(
        call(headers(&token), change),
        core(&socket, vec![yes.clone(), saved])
    );
    assert_eq!(reply.status(), StatusCode::OK);
    assert_eq!(asked[1].0["op"], "update_preferences");
    assert_eq!(asked[1].0["token"], token.as_str());
    assert!(!updates.snapshot().settings.unwrap().p2p);

    let manifest = bundle::preview(&bytes, &key).unwrap().manifest_sha256;
    let request_id = "aabbccdd-0123-4123-a123-123456789abc";
    let install =
        serde_json::json!({"action":"install","request_id":request_id,"manifest_sha256":manifest});
    let (reply, _) = tokio::join!(
        call(headers(&token), install.clone()),
        core(&socket, vec![yes.clone()])
    );
    assert_eq!(
        reply.status(),
        StatusCode::GONE,
        "nothing is downloaded yet"
    );

    let verified = verify(&release_for(&bytes, 120), file(&bytes), move || {
        Ok(Trust { key, board: BOARD })
    })
    .unwrap();
    *lock(&updates.ready) = Some(verified.ready);
    updates.set(|s| {
        s.phase = Phase::Ready;
        s.epoch = Some(120);
        s.manifest_sha256 = manifest.clone();
    });
    let free = serde_json::json!({"available":true,"can_submit":true,"receipt":null});
    let received = serde_json::json!({"state":"received","request_id":request_id,"manifest_sha256":manifest,"epoch":120});
    let (reply, asked) = tokio::join!(
        call(headers(&token), install.clone()),
        core(&socket, vec![yes.clone(), free, received])
    );
    assert_eq!(reply.status(), StatusCode::ACCEPTED);
    assert!(asked[2].1 == bytes);
    let running = serde_json::json!({"available":true,"can_submit":true,"receipt":{
        "phase":"running","request_id":"bbbbccdd-0123-4123-a123-123456789abc"}});
    let (reply, _) = tokio::join!(
        call(headers(&token), install),
        core(&socket, vec![yes, running])
    );
    assert_eq!(reply.status(), StatusCode::CONFLICT);
}

#[test]
fn downloads_stay_on_known_hosts() {
    assert!(allowed_host("api.github.com"));
    for bad in ["github.com.example.org", "192.168.1.1", "raw.example", ""] {
        assert!(!allowed_host(bad));
    }
}

#[tokio::test]
async fn oversized_and_malformed_requests_are_refused_before_core_is_asked() {
    use tower::ServiceExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("core.sock");
    let socket = UnixListener::bind(&path).unwrap();
    let mut app = super::super::tests::app(path);
    app.updates = Some(Arc::default());
    let router = Router::new().route(PATH, route()).with_state(app);
    let send = |body: String| {
        let request = axum::http::Request::post(PATH)
            .header(header::AUTHORIZATION, format!("Bearer {}", "a".repeat(64)))
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body))
            .unwrap();
        router.clone().oneshot(request)
    };
    let status = r#"{"action":"status"}"#;
    for bad in [format!("{status:1025}"), "{".into(), "[]".into()] {
        let reply = send(bad).await.unwrap();
        assert_eq!(reply.status(), StatusCode::BAD_REQUEST);
    }
    let yes = serde_json::json!({"update_preview_authorized":true});
    let (reply, _) = tokio::join!(send(format!("{status:1024}")), core(&socket, vec![yes]));
    assert_eq!(reply.unwrap().status(), StatusCode::OK);
}

#[test]
fn stable_skips_preview_tags_and_invalidates_cached_beta_offline() {
    for tag in ["app-217-preview", "v1.2.3-RC.1", "beta2", "app-nightly"] {
        let rows = serde_json::json!([{"tag_name":tag,"draft":false,"prerelease":false,"assets":[asset(tag,&name(217),1000)]}]);
        let (found, _) = from_github(&serde_json::to_vec(&rows).unwrap(), BOARD).unwrap();
        assert!(choose(found, 213, false).is_none());
    }
    assert!(!preview_tag("app-217"));
    let (bytes, key) = update_preview::tests::fixture();
    let mut release = release_for(&bytes, 120);
    release.preview = true;
    let verified = verify(&release, file(&bytes), || Ok(Trust { key, board: BOARD })).unwrap();
    let updates = Updates::default();
    *lock(&updates.ready) = Some(verified.ready);
    updates.set(|s| {
        s.epoch = Some(120);
        s.manifest_sha256 = verified.preview.manifest_sha256;
        s.phase = Phase::Ready;
    });
    updates.apply_settings(Some(UpdateSettings::default()));
    assert!(lock(&updates.ready).is_none());
    let status = updates.snapshot();
    assert!(
        status.phase == Phase::Idle && status.manifest_sha256.is_empty() && status.epoch.is_none()
    );
}
