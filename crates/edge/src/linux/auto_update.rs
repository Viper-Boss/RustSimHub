// SPDX-License-Identifier: AGPL-3.0-only
//! Finds, downloads and verifies new signed packages in the background, and
//! shares verified ones over BitTorrent. Wi-Fi only: every socket is bound to
//! wlan0, so nothing here can use cellular data. Installing always needs the
//! owner and goes through the same Core submission as a browser upload.
use super::*;
use axum::{body::HttpBody, extract::rejection::JsonRejection, http::Uri, routing::MethodRouter};
use hyper::body::Incoming;
use rustsimhub_bt::{bencode, Client, Hash, Info, Item, Link, Options};
use rustsimhub_update::{bundle, store::read_root_release_key};
use rustsimhub_wire::UpdateSettings;
use std::{
    fs::File,
    future::poll_fn,
    io,
    net::{Ipv4Addr, SocketAddrV4},
    os::unix::fs::FileExt,
    pin::Pin,
    sync::{
        atomic::{AtomicU64, Ordering},
        MutexGuard, PoisonError,
    },
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{sync::Notify, time::sleep};
use update_preview::{device_trust, selected, Trust, SELECTED};

mod cache;

pub(super) const PATH: &str = "/api/update/v1/auto";
const REPOSITORY: &str = "Viper-Boss/RustSimHub";
const FEED: &str = "rustsimhub-update.feed";
const CACHE: &str = "/var/tmp/rustsimhub-update";
const INTERFACE: &str = "wlan0";
const PORT: u16 = 47577;
const UPLOAD_RATE: u64 = 128 << 10;
const DOWNLOAD_RATE: u64 = 1536 << 10;
/// Below this average GitHub is left for BitTorrent.
const SLOW: u64 = 32 << 10;
const WINDOW: Duration = Duration::from_secs(30);
const STALLED: Duration = Duration::from_secs(180);
const RESERVE: u64 = 48 << 20;
const FIRST_CHECK: Duration = Duration::from_secs(60);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
const RETRY_AFTER: Duration = Duration::from_secs(30 * 60);
const FEED_EVERY: Duration = Duration::from_secs(3600);
/// Public DHT entry points, used only to find the first few nodes.
const ROUTERS: [(&str, u16); 4] = [
    ("router.bittorrent.com", 6881),
    ("dht.transmissionbt.com", 6881),
    ("router.utorrent.com", 6881),
    ("dht.libtorrent.org", 25401),
];
const PUBLIC_DNS: [Ipv4Addr; 2] = [Ipv4Addr::new(223, 5, 5, 5), Ipv4Addr::new(8, 8, 8, 8)];

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    #[default]
    Idle,
    Checking,
    Available,
    Downloading,
    Verifying,
    Ready,
    Error,
}

/// What the owner sees. Nothing here is secret or identifies the device.
#[derive(Clone, Default, serde::Serialize)]
struct Status {
    phase: Phase,
    settings: Option<UpdateSettings>,
    current: Option<u64>,
    epoch: Option<u64>,
    tag: String,
    done: u64,
    total: u64,
    via: &'static str,
    error: &'static str,
    checked: Option<u64>,
    failed: bool,
    wifi: bool,
    preview_only: Option<u64>,
    manifest_sha256: String,
    schema_min: u32,
    schema_max: u32,
    peers: usize,
    uploaded: u64,
}

#[derive(Clone)]
struct Ready {
    epoch: u64,
    preview: bool,
    manifest: String,
    file: Arc<File>,
    length: u64,
    info: Arc<Info>,
}

#[derive(Default)]
pub(super) struct Updates {
    status: Mutex<Status>,
    done: Arc<AtomicU64>,
    ready: Mutex<Option<Ready>>,
    client: Mutex<Option<Arc<Client>>>,
    /// Set by the owner; `true` also downloads when automatic downloads are off.
    request: Mutex<Option<bool>>,
    wake: Notify,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Updates {
    fn set(&self, change: impl FnOnce(&mut Status)) {
        change(&mut lock(&self.status));
    }
    fn snapshot(&self) -> Status {
        let mut status = lock(&self.status).clone();
        if status.phase == Phase::Downloading {
            status.done = self.done.load(Ordering::Relaxed).min(status.total);
        }
        if let Some(client) = &*lock(&self.client) {
            (status.peers, status.uploaded) = client.stats();
        }
        status
    }
    fn apply_settings(&self, settings: Option<UpdateSettings>) {
        let mut ready = lock(&self.ready);
        let drop_preview = ready
            .as_ref()
            .is_some_and(|r| r.preview && !settings.is_some_and(|s| s.beta));
        if drop_preview {
            if let (Some(file), Some(client)) = (ready.take(), lock(&self.client).clone()) {
                client.remove(&file.info.hash());
            }
        }
        self.set(|s| {
            s.settings = settings;
            if drop_preview {
                s.phase = Phase::Idle;
                s.manifest_sha256.clear();
                s.epoch = None;
                s.tag.clear();
                s.total = 0;
                s.done = 0;
                s.checked = None;
            }
        });
    }

    fn busy(&self) -> bool {
        matches!(
            lock(&self.status).phase,
            Phase::Checking | Phase::Downloading | Phase::Verifying
        )
    }
}

// ---- Release information ----

#[derive(Clone, Debug, PartialEq, Eq)]
struct Release {
    epoch: u64,
    tag: String,
    preview: bool,
    name: String,
    length: u64,
    sha256: Option<[u8; 32]>,
    url: Option<String>,
    torrent: Option<Hash>,
}

fn preview_tag(tag: &str) -> bool {
    tag.split(['.', '-', '_', '+']).any(|part| {
        let name = part.trim_end_matches(|c: char| c.is_ascii_digit());
        ["preview", "alpha", "beta", "nightly", "rc", "dev"]
            .iter()
            .any(|word| name.eq_ignore_ascii_case(word))
    })
}

fn valid_tag(tag: &str) -> bool {
    (1..=96).contains(&tag.len())
        && tag.as_bytes()[0].is_ascii_alphanumeric()
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

/// The epoch in an asset name, if the package is meant for this board.
fn package_epoch(name: &str, board: &str) -> Option<u64> {
    let digits = name
        .strip_prefix("rustsimhub-")?
        .strip_prefix(board)?
        .strip_prefix('-')?
        .strip_suffix(".rshapp")?;
    let epoch: u64 = digits.parse().ok()?;
    (digits.len() <= 15 && epoch > 0 && epoch.to_string() == digits).then_some(epoch)
}

fn valid_length(length: u64) -> bool {
    (1..=bundle::MAX_BUNDLE as u64).contains(&length)
}

fn hex32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut out = [0; 32];
    for (byte, pair) in out.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// Packages, and feed addresses with whether they are for previews.
type Listed = (Vec<Release>, Vec<(bool, String)>);

/// Packages for this board and feed addresses from the GitHub release list.
fn from_github(body: &[u8], board: &str) -> Option<Listed> {
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        size: u64,
        browser_download_url: String,
        digest: Option<String>,
    }
    #[derive(Deserialize)]
    struct Entry {
        tag_name: String,
        draft: bool,
        prerelease: bool,
        assets: Vec<Asset>,
    }
    let entries: Vec<Entry> = serde_json::from_slice(body).ok()?;
    let mut releases = Vec::new();
    let mut feeds = Vec::new();
    for entry in entries {
        if entry.draft || !valid_tag(&entry.tag_name) {
            continue;
        }
        let preview = entry.prerelease || preview_tag(&entry.tag_name);
        let base = format!(
            "https://github.com/{REPOSITORY}/releases/download/{}/",
            entry.tag_name
        );
        for asset in entry.assets {
            if asset.browser_download_url != format!("{base}{}", asset.name) {
                continue;
            }
            if asset.name == FEED && !feeds.iter().any(|(beta, _)| *beta == preview) {
                feeds.push((preview, asset.browser_download_url));
            } else if let Some(epoch) = package_epoch(&asset.name, board) {
                if valid_length(asset.size) {
                    releases.push(Release {
                        epoch,
                        tag: entry.tag_name.clone(),
                        preview,
                        name: asset.name,
                        length: asset.size,
                        sha256: asset
                            .digest
                            .as_deref()
                            .and_then(|d| hex32(d.strip_prefix("sha256:")?)),
                        url: Some(asset.browser_download_url),
                        torrent: None,
                    });
                }
            }
        }
    }
    Some((releases, feeds))
}

fn channel_name(beta: bool) -> &'static str {
    if beta {
        "rustsimhub/beta"
    } else {
        "rustsimhub/stable"
    }
}

/// The package for this board in an already verified feed.
fn from_feed(item: &Item, board: &str) -> Option<Release> {
    let value = bencode::decode(&item.value)?;
    let text =
        |value: &bencode::Value, key: &str| String::from_utf8(value.bytes(key)?.to_vec()).ok();
    let tag = text(&value, "t").filter(|tag| valid_tag(tag))?;
    let preview = match value.int("p")? {
        0 => false,
        1 => true,
        _ => return None,
    };
    if item.channel != channel_name(preview) || !preview && preview_tag(&tag) {
        return None;
    }
    value.list("f")?.iter().find_map(|file| {
        let name = text(file, "n")?;
        let length = u64::try_from(file.int("l")?).ok()?;
        Some(Release {
            epoch: package_epoch(&name, board).filter(|_| valid_length(length))?,
            tag: tag.clone(),
            preview,
            url: Some(format!(
                "https://github.com/{REPOSITORY}/releases/download/{tag}/{name}"
            )),
            name,
            length,
            sha256: Some(file.bytes("s")?.try_into().ok()?),
            torrent: Some(file.bytes("h")?.try_into().ok()?),
        })
    })
}

/// The newest package above `installed`. Signed feed entries win over the
/// unsigned GitHub list for the same version.
fn choose(mut found: Vec<Release>, installed: u64, beta: bool) -> Option<Release> {
    found.retain(|r| r.epoch > installed && (beta || !r.preview));
    found.sort_by_key(|r| (r.epoch, r.torrent.is_some()));
    found.pop()
}

// ---- Network ----

struct Wifi {
    source: Ipv4Addr,
    dns: Vec<Ipv4Addr>,
}

struct Fetched {
    body: Incoming,
    partial: bool,
    connection: tokio::task::JoinHandle<()>,
}
impl Drop for Fetched {
    fn drop(&mut self) {
        self.connection.abort();
    }
}

impl Fetched {
    async fn chunk(&mut self) -> Result<Option<Bytes>> {
        loop {
            let frame = timeout(
                WINDOW,
                poll_fn(|cx| Pin::new(&mut self.body).poll_frame(cx)),
            )
            .await
            .map_err(|_| "download stalled")?;
            match frame {
                None => return Ok(None),
                Some(Err(_)) => return Err("download interrupted"),
                Some(Ok(frame)) => {
                    if let Ok(data) = frame.into_data() {
                        return Ok(Some(data));
                    }
                }
            }
        }
    }
    async fn bytes(mut self, limit: usize) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        while let Some(chunk) = self.chunk().await? {
            if out.len() + chunk.len() > limit {
                return Err("response exceeds limit");
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }
}

fn allowed_host(host: &str) -> bool {
    matches!(
        host,
        "api.github.com"
            | "github.com"
            | "release-assets.githubusercontent.com"
            | "objects.githubusercontent.com"
    )
}

impl Wifi {
    /// `None` while the device is not connected to a Wi-Fi network.
    fn current() -> Option<Self> {
        let source = *addresses::wlan0().first()?;
        let routes = std::fs::read_to_string("/proc/net/route").ok()?;
        let gateway = addresses::wlan0_gateway(&routes)?;
        Some(Self {
            source,
            dns: [gateway].into_iter().chain(PUBLIC_DNS).collect(),
        })
    }

    fn link(&self) -> Link {
        Link {
            source: self.source,
            interface: Some(INTERFACE.into()),
            local: false,
        }
    }

    async fn resolve(&self, host: &str) -> Result<Ipv4Addr> {
        for dns in &self.dns {
            if let Ok(ip) = network_test::resolve_ipv4(self.source, *dns, INTERFACE, host).await {
                return Ok(ip);
            }
        }
        Err("name lookup failed")
    }

    async fn get(&self, url: &str, from: u64) -> Result<Fetched> {
        let mut target: Uri = url.parse().map_err(|_| "invalid address")?;
        for _ in 0..4 {
            let host = target
                .host()
                .filter(|host| allowed_host(host))
                .ok_or("unexpected host")?
                .to_owned();
            if target.scheme_str() != Some("https") || target.port_u16().unwrap_or(443) != 443 {
                return Err("unexpected address");
            }
            let request = async {
                let ip = self.resolve(&host).await?;
                let tcp =
                    network_test::connect_ipv4(self.source, INTERFACE, SocketAddrV4::new(ip, 443))
                        .await?;
                let tls = network_test::connect_tls(tcp, &host).await?;
                let (mut sender, connection) =
                    hyper::client::conn::http1::handshake(TokioIo::new(tls))
                        .await
                        .map_err(|_| "HTTPS failed")?;
                let connection = tokio::spawn(async move {
                    let _ = connection.await;
                });
                let path = target.path_and_query().map_or("/", |path| path.as_str());
                let mut request = hyper::Request::get(path)
                    .header(header::HOST, &host)
                    .header(header::USER_AGENT, "RustSimHub-update/1")
                    .header(header::ACCEPT_ENCODING, "identity");
                if from > 0 {
                    request = request.header(header::RANGE, format!("bytes={from}-"));
                }
                let request = request
                    .body(axum::body::Body::empty())
                    .map_err(|_| "invalid request")?;
                let reply = sender.send_request(request).await;
                Ok::<_, &'static str>((reply.map_err(|_| "HTTPS failed"), connection))
            };
            let (reply, connection) = timeout(WINDOW, request)
                .await
                .map_err(|_| "HTTPS timeout")??;
            let (head, body) = match reply {
                Ok(reply) => reply.into_parts(),
                Err(error) => {
                    connection.abort();
                    return Err(error);
                }
            };
            let fetched = Fetched {
                body,
                partial: head.status == StatusCode::PARTIAL_CONTENT,
                connection,
            };
            if head.status.is_redirection() {
                target = head
                    .headers
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok()?.parse().ok())
                    .ok_or("invalid redirect")?;
                continue;
            }
            return if head.status == StatusCode::OK || fetched.partial {
                Ok(fetched)
            } else {
                Err("server refused")
            };
        }
        Err("too many redirects")
    }
}

// Read the running package's signed identity without opening its payload.
struct Installed {
    board: &'static str,
    epoch: u64,
}

fn installed(directory: &Path, key: &[u8; 32]) -> Option<Installed> {
    let (_, _, verified, board) = selected(directory, key)?;
    Some(Installed {
        board,
        epoch: verified.epoch,
    })
}

// ---- Background work ----

async fn core_preferences(
    app: &App,
    token: Option<String>,
    set: Option<UpdateSettings>,
) -> std::result::Result<UpdateSettings, StatusCode> {
    let request = rustsimhub_wire::AuthRequest {
        protocol: AUTH_PROTOCOL,
        id: "update-preferences".into(),
        command: AuthCommand::UpdatePreferences { token, set },
    };
    let body = serde_json::to_vec(&request).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let reply = forward(app, &body, &request.id)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let mut reply: CoreResponse =
        serde_json::from_slice(&reply).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if reply.result["error"] == "denied" {
        return Err(StatusCode::FORBIDDEN);
    }
    serde_json::from_value(reply.result["update_preferences"].take())
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

fn part_file(truncate: bool) -> io::Result<File> {
    cache::open(Path::new(CACHE), truncate)
}

struct Verified {
    preview: bundle::Preview,
    ready: Ready,
}

/// Checks the finished file against the release key. The feed or GitHub only
/// said what to fetch; this decides whether it can be offered.
fn verify(
    release: &Release,
    file: File,
    trust: impl FnOnce() -> std::result::Result<Trust, rustsimhub_update::Error>,
) -> Result<Verified> {
    let mut bytes = vec![0; release.length as usize];
    file.read_exact_at(&mut bytes, 0)
        .map_err(|_| "file unavailable")?;
    if release
        .sha256
        .is_some_and(|want| Sha256::digest(&bytes)[..] != want)
    {
        return Err("signature");
    }
    let key = trust().map_err(|_| "release key unavailable")?;
    let preview = bundle::preview_for(key.board, &bytes, &key.key).map_err(|_| "signature")?;
    if preview.epoch != release.epoch {
        return Err("signature");
    }
    drop(bytes);
    let info = Info::build(&release.name, release.length, &file).map_err(|_| "file unavailable")?;
    let manifest = preview.manifest_sha256.clone();
    Ok(Verified {
        preview,
        ready: Ready {
            epoch: release.epoch,
            preview: release.preview,
            manifest,
            length: release.length,
            file: Arc::new(file),
            info: Arc::new(info),
        },
    })
}

struct Worker {
    app: App,
    updates: Arc<Updates>,
    key: [u8; 32],
    installed: Installed,
    feeds: Vec<Item>,
    link: Option<Link>,
}

impl Worker {
    fn client(&self) -> Option<Arc<Client>> {
        lock(&self.updates.client).clone()
    }

    /// Follows the owner's choice and the current Wi-Fi address.
    async fn connect(&mut self, wifi: Option<&Wifi>, p2p: bool) {
        let wanted = wifi.filter(|_| p2p).map(Wifi::link);
        if wanted == self.link && wanted.is_some() == self.client().is_some() {
            return;
        }
        *lock(&self.updates.client) = None;
        self.link = None;
        let (Some(wifi), Some(link)) = (wifi, wanted) else {
            return;
        };
        let mut bootstrap = Vec::new();
        for (host, port) in ROUTERS {
            if let Ok(ip) = wifi.resolve(host).await {
                bootstrap.push(SocketAddrV4::new(ip, port));
            }
        }
        let Ok(client) = Client::new(Options {
            link: link.clone(),
            port: PORT,
            upload: UPLOAD_RATE,
            bootstrap,
        }) else {
            return;
        };
        if let Some(ready) = lock(&self.updates.ready).clone() {
            client.seed(ready.info, ready.file);
        }
        self.link = Some(link);
        *lock(&self.updates.client) = Some(Arc::new(client));
    }

    fn hold(&mut self, item: Item) {
        self.feeds
            .retain(|held| held.channel != item.channel || held.seq > item.seq);
        if !self.feeds.iter().any(|held| held.channel == item.channel) {
            self.feeds.push(item);
        }
    }

    /// Asks the DHT for newer feeds and keeps the held ones alive there.
    async fn refresh_feeds(&mut self, beta: bool) -> bool {
        let Some(client) = self.client() else {
            return false;
        };
        let mut found = false;
        for channel in [false, true].into_iter().filter(|c| beta || !c) {
            let name = channel_name(channel);
            let held = self.feeds.iter().find(|item| item.channel == name).cloned();
            let search = client.feed(&self.key, name, held);
            if let Ok(Ok(Some(item))) = timeout(Duration::from_secs(90), search).await {
                self.hold(item);
                found = true;
            }
        }
        found
    }

    async fn github(&mut self, wifi: &Wifi, beta: bool) -> Result<Vec<Release>> {
        let url = format!("https://api.github.com/repos/{REPOSITORY}/releases?per_page=20");
        let body = wifi.get(&url, 0).await?.bytes(2 << 20).await?;
        let (releases, feeds) =
            from_github(&body, self.installed.board).ok_or("invalid release list")?;
        for (channel, url) in feeds.into_iter().filter(|(channel, _)| beta || !channel) {
            let Ok(feed) = wifi.get(&url, 0).await else {
                continue;
            };
            if let Ok(bytes) = feed.bytes(4096).await {
                if let Some(item) = Item::parse(&bytes, &self.key, channel_name(channel)) {
                    self.hold(item);
                }
            }
        }
        Ok(releases)
    }

    /// One complete check. Returns whether a source could be reached.
    async fn check(&mut self, settings: UpdateSettings, download: bool) -> bool {
        let updates = self.updates.clone();
        let wifi = Wifi::current();
        updates.set(|s| s.wifi = wifi.is_some());
        self.connect(wifi.as_ref(), settings.p2p).await;
        let Some(wifi) = wifi else {
            return false;
        };
        let held = lock(&updates.ready).as_ref().map(|ready| ready.epoch);
        updates.set(|s| {
            if held.is_none() {
                s.phase = Phase::Checking;
            }
        });
        let listed = timeout(Duration::from_secs(120), self.github(&wifi, settings.beta))
            .await
            .unwrap_or(Err("release list timeout"));
        let signed = self.refresh_feeds(settings.beta).await;
        let reached = listed.is_ok() || signed;
        let mut found = listed.unwrap_or_default();
        found.extend(
            self.feeds
                .iter()
                .filter_map(|item| from_feed(item, self.installed.board)),
        );
        let installed = self.installed.epoch;
        let best = choose(found.clone(), installed, settings.beta);
        let preview_only = best
            .is_none()
            .then(|| choose(found, installed, true).map(|r| r.epoch))
            .flatten();
        updates.set(|s| {
            s.failed = !reached;
            s.preview_only = preview_only;
            if reached {
                s.checked = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .map(|now| now.as_secs());
            }
        });
        let Some(release) = best.filter(|release| held.is_none_or(|held| release.epoch > held))
        else {
            updates.set(|s| {
                if held.is_none() {
                    s.phase = Phase::Idle;
                }
            });
            return reached;
        };
        if !settings.auto && !download {
            // An older verified package stays installable.
            updates.set(|s| {
                if held.is_none() {
                    s.phase = Phase::Available;
                    s.epoch = Some(release.epoch);
                    s.tag = release.tag;
                    s.total = release.length;
                }
            });
            return reached;
        }
        self.fetch(&wifi, release).await && reached
    }

    fn discard(&self) {
        let old = lock(&self.updates.ready).take();
        if let (Some(old), Some(client)) = (old, self.client()) {
            client.remove(&old.info.hash());
        }
    }

    async fn fetch(&mut self, wifi: &Wifi, release: Release) -> bool {
        let updates = self.updates.clone();
        // The old file is replaced below, so it can no longer be offered.
        self.discard();
        updates.done.store(0, Ordering::Relaxed);
        updates.set(|s| {
            s.phase = Phase::Downloading;
            s.epoch = Some(release.epoch);
            s.tag = release.tag.clone();
            s.total = release.length;
            s.error = "";
            s.manifest_sha256.clear();
        });
        let mut problem = "download";
        for bt in [false, true, false] {
            let client = self.client().filter(|_| release.torrent.is_some());
            let result = if bt {
                let Some(client) = &client else { continue };
                updates.set(|s| s.via = "bt");
                self.download_from_peers(client, &release).await
            } else {
                updates.set(|s| s.via = "github");
                self.download_from_server(wifi, &release, client.is_some())
                    .await
            };
            let file = match result {
                Ok(file) => file,
                Err(reason) => {
                    if reason == "space" {
                        problem = "space";
                        break;
                    }
                    continue;
                }
            };
            updates.set(|s| s.phase = Phase::Verifying);
            let checked = release.clone();
            let verified =
                tokio::task::spawn_blocking(move || verify(&checked, file, device_trust))
                    .await
                    .unwrap_or(Err("verification failed"));
            match verified {
                Ok(Verified { preview, ready }) => {
                    if !updates
                        .snapshot()
                        .settings
                        .is_some_and(|s| s.beta || !ready.preview)
                    {
                        updates.set(|s| s.phase = Phase::Idle);
                        return false;
                    }
                    if let Some(client) = self.client() {
                        client.seed(ready.info.clone(), ready.file.clone());
                    }
                    *lock(&updates.ready) = Some(ready);
                    updates.set(|s| {
                        s.phase = Phase::Ready;
                        s.done = s.total;
                        s.manifest_sha256 = preview.manifest_sha256;
                        s.schema_min = preview.schema_min;
                        s.schema_max = preview.schema_max;
                    });
                    return true;
                }
                Err(reason) => {
                    // Never resume a file that failed, whatever its source.
                    let _ = part_file(true);
                    problem = if reason == "signature" {
                        "signature"
                    } else {
                        "download"
                    };
                    updates.set(|s| s.phase = Phase::Downloading);
                }
            }
        }
        updates.set(|s| {
            s.phase = Phase::Error;
            s.error = problem;
        });
        // Fetching a wrongly signed package again soon would not help.
        problem == "signature"
    }

    fn open(&self, release: &Release, truncate: bool) -> Result<File> {
        let file = part_file(truncate).map_err(|_| "file unavailable")?;
        let held = file.metadata().map_err(|_| "file unavailable")?.len();
        let free = fs2::available_space(CACHE).map_err(|_| "file unavailable")?;
        if free < release.length.saturating_sub(held) + RESERVE {
            return Err("space");
        }
        Ok(file)
    }

    async fn download_from_server(
        &self,
        wifi: &Wifi,
        release: &Release,
        other: bool,
    ) -> Result<File> {
        let url = release.url.as_deref().ok_or("no address")?;
        let done = &self.updates.done;
        let file = self.open(release, true)?;
        let mut at = 0;
        let mut attempts = 0;
        loop {
            let result = async {
                let mut reply = wifi.get(url, at).await?;
                if !reply.partial {
                    at = 0;
                }
                let start = Instant::now();
                let (mut window, mut mark, first) = (start, at, at);
                while let Some(chunk) = reply.chunk().await? {
                    if at + chunk.len() as u64 > release.length {
                        return Err("unexpected length");
                    }
                    file.write_all_at(&chunk, at)
                        .map_err(|_| "file unavailable")?;
                    at += chunk.len() as u64;
                    done.store(at, Ordering::Relaxed);
                    if window.elapsed() >= WINDOW {
                        if other && at - mark < SLOW * window.elapsed().as_secs() {
                            return Err("slow");
                        }
                        (window, mark) = (Instant::now(), at);
                    }
                    // Leave room on the Wi-Fi link for calls and the web page.
                    let due = Duration::from_millis((at - first) * 1000 / DOWNLOAD_RATE);
                    sleep(due.saturating_sub(start.elapsed())).await;
                }
                if at == release.length {
                    Ok(())
                } else {
                    Err("download interrupted")
                }
            }
            .await;
            attempts += 1;
            match result {
                Ok(()) => return Ok(file),
                Err("slow") => return Err("slow"),
                Err(error) if attempts >= if other { 2 } else { 5 } => return Err(error),
                Err(_) => sleep(Duration::from_secs(5)).await,
            }
        }
    }

    async fn download_from_peers(&self, client: &Client, release: &Release) -> Result<File> {
        let hash = release.torrent.ok_or("no torrent")?;
        let file = Arc::new(self.open(release, true)?);
        let done = &self.updates.done;
        done.store(0, Ordering::Relaxed);
        {
            let download = client.download(hash, release.length, file.clone(), &[], done.clone());
            tokio::pin!(download);
            let mut before = 0;
            loop {
                tokio::select! {
                    result = &mut download => {
                        result.map_err(|_| "download failed")?;
                        break;
                    }
                    _ = sleep(STALLED) => {
                        let now = done.load(Ordering::Relaxed);
                        if now == before {
                            return Err("no peers");
                        }
                        before = now;
                    }
                }
            }
        }
        // A session that is still closing may hold the last reference.
        file.try_clone().map_err(|_| "file unavailable")
    }

    async fn run(mut self) {
        let updates = self.updates.clone();
        let mut request: Option<bool> = None;
        let mut next_check = Instant::now() + FIRST_CHECK;
        let mut next_feed = Instant::now() + FEED_EVERY;
        let mut next_cleanup = Instant::now();
        loop {
            // Between downloads only, including when auto-download is off.
            if Instant::now() >= next_cleanup {
                next_cleanup = Instant::now() + CHECK_EVERY;
                if lock(&updates.ready).is_none() {
                    let _ = cache::expire(Path::new(CACHE), SystemTime::now());
                }
            }
            let settings = core_preferences(&self.app, None, None).await.ok();
            updates.apply_settings(settings);
            // A request survives being interrupted by its own wake-up.
            if let Some(download) = lock(&updates.request).take() {
                request = Some(download || request == Some(true));
            }
            // Without a confirmed choice nothing is fetched or shared.
            let Some(settings) = settings else {
                *lock(&updates.client) = None;
                sleep(WINDOW).await;
                continue;
            };
            let now = Instant::now();
            let work = async {
                if request.is_some() || now >= next_check {
                    let reached = self.check(settings, request == Some(true)).await;
                    request = None;
                    next_feed = Instant::now() + FEED_EVERY;
                    next_check = Instant::now() + if reached { CHECK_EVERY } else { RETRY_AFTER };
                    return;
                }
                let wifi = Wifi::current();
                updates.set(|s| s.wifi = wifi.is_some());
                self.connect(wifi.as_ref(), settings.p2p).await;
                if now >= next_feed {
                    self.refresh_feeds(settings.beta).await;
                    next_feed = Instant::now() + FEED_EVERY;
                }
                sleep(WINDOW).await;
            };
            // A changed setting or a request interrupts whatever is running.
            tokio::select! {
                _ = work => {}
                _ = updates.wake.notified() => {
                    updates.set(|s| if s.phase != Phase::Ready { s.phase = Phase::Idle });
                }
            }
        }
    }
}

pub(super) async fn run(app: App) {
    let Some(updates) = app.updates.clone() else {
        return;
    };
    // Let calls, SMS and the page start first.
    sleep(Duration::from_secs(20)).await;
    let found = tokio::task::spawn_blocking(|| {
        let key = read_root_release_key().ok()?;
        Some((key, installed(Path::new(SELECTED), &key)?))
    })
    .await;
    // A development installation has no signed version to compare with.
    let Ok(Some((key, installed))) = found else {
        updates.set(|s| {
            s.phase = Phase::Error;
            s.error = "unavailable";
        });
        return;
    };
    updates.set(|s| s.current = Some(installed.epoch));
    Worker {
        app,
        updates,
        key,
        installed,
        feeds: Vec::new(),
        link: None,
    }
    .run()
    .await;
}

// ---- Owner requests ----

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    // Braces matter: a unit variant would accept unknown fields.
    Status {},
    Check {
        download: bool,
    },
    Settings {
        settings: UpdateSettings,
    },
    Install {
        request_id: String,
        manifest_sha256: String,
    },
}

pub(super) fn route() -> MethodRouter<App> {
    post(api).layer(DefaultBodyLimit::max(1024))
}

async fn api(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    action: std::result::Result<axum::Json<Action>, JsonRejection>,
) -> Response {
    let action = action.ok().map(|axum::Json(action)| action);
    owner_request(&app, &headers, action, device_trust).await
}

async fn owner_request(
    app: &App,
    headers: &axum::http::HeaderMap,
    action: Option<Action>,
    trust: impl FnOnce() -> std::result::Result<Trust, rustsimhub_update::Error> + Send + 'static,
) -> Response {
    let Some(token) = update_preview::bearer(headers) else {
        return denied(StatusCode::UNAUTHORIZED);
    };
    if !app.rate.lock().is_ok_and(|mut rate| rate.take()) {
        return denied(StatusCode::TOO_MANY_REQUESTS);
    }
    let Some(action) = action else {
        return denied(StatusCode::BAD_REQUEST);
    };
    if let Err(status) = update_preview::authorize(app, token).await {
        return denied(status);
    }
    let Some(updates) = &app.updates else {
        return denied(StatusCode::NOT_FOUND);
    };
    match action {
        Action::Status {} => {}
        Action::Check { download } => {
            if !updates.busy() {
                let mut pending = lock(&updates.request);
                *pending = Some(download || *pending == Some(true));
                updates.wake.notify_one();
            }
        }
        Action::Settings { settings } => {
            match core_preferences(app, Some(token.into()), Some(settings)).await {
                Ok(saved) => {
                    updates.apply_settings(Some(saved));
                    if !saved.p2p {
                        // Sharing stops now, not at the next check.
                        *lock(&updates.client) = None;
                    }
                    *lock(&updates.request) = Some(false);
                    updates.wake.notify_one();
                }
                Err(status) => return denied(status),
            }
        }
        Action::Install {
            request_id,
            manifest_sha256,
        } => {
            if !rustsimhub_wire::UpdateUpload::valid_reference(&request_id, &manifest_sha256) {
                return denied(StatusCode::BAD_REQUEST);
            }
            let ready = lock(&updates.ready).clone();
            let Some(ready) = ready.filter(|r| {
                let status = updates.snapshot();
                status.phase == Phase::Ready
                    && r.manifest == manifest_sha256
                    && status.manifest_sha256 == manifest_sha256
                    && status.epoch == Some(r.epoch)
                    && status.settings.is_some_and(|s| !r.preview || s.beta)
            }) else {
                return denied(StatusCode::GONE);
            };
            let read = move || {
                let mut bytes = vec![0; ready.length as usize];
                ready.file.read_exact_at(&mut bytes, 0)?;
                Ok(bytes)
            };
            let reference = (request_id.as_str(), manifest_sha256.as_str());
            return update_preview::submit_cached(app, token, reference, read, trust).await;
        }
    }
    axum::Json(updates.snapshot()).into_response()
}

#[cfg(test)]
mod tests;
