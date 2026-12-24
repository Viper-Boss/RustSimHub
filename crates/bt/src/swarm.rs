// SPDX-License-Identifier: AGPL-3.0-only
use crate::{
    dht::{Dht, Item},
    peer::{read_handshake, send_handshake, Session, Torrent},
    torrent::{Info, Storage, MAX_LENGTH},
    Error, Hash, Link,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    net::SocketAddrV4,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, PoisonError,
    },
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    task::{AbortHandle, JoinSet},
    time::{sleep, timeout, Instant},
};

const MAX_OUTGOING: usize = 6;
const MAX_INCOMING: usize = 4;
const ANNOUNCE: Duration = Duration::from_secs(25 * 60);

pub struct Options {
    pub link: Link,
    /// Accepts other peers here; any free port is used if it is taken.
    pub port: u16,
    /// Total upload rate in bytes per second.
    pub upload: u64,
    /// First DHT nodes, already resolved.
    pub bootstrap: Vec<SocketAddrV4>,
}

pub(crate) struct Shared {
    dht: Dht,
    id: Hash,
    port: u16,
    upload: u64,
    next_upload: Mutex<Instant>,
    torrents: Mutex<HashMap<Hash, Arc<Torrent>>>,
    pub peers: AtomicUsize,
    pub uploaded: AtomicU64,
}

impl Shared {
    /// Reserves upload capacity and returns when the block may be sent.
    pub fn upload_slot(&self, size: usize) -> Instant {
        let mut next = self
            .next_upload
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let slot = (*next).max(Instant::now());
        *next = slot + Duration::from_secs_f64(size as f64 / self.upload.max(1) as f64);
        slot
    }

    fn torrents(&self) -> std::sync::MutexGuard<'_, HashMap<Hash, Arc<Torrent>>> {
        self.torrents.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn serve(self: Arc<Self>, mut stream: TcpStream) {
        let opened = timeout(Duration::from_secs(8), async {
            let hello = read_handshake(&mut stream).await?;
            let torrent = self.torrents().get(&hello.hash).cloned();
            let torrent = torrent
                .filter(|_| hello.id != self.id)
                .ok_or(Error::Useless)?;
            send_handshake(&mut stream, &hello.hash, &self.id).await?;
            Ok::<_, Error>((torrent, hello.extended))
        })
        .await;
        if let Ok(Ok((torrent, extended))) = opened {
            Session::new(self, torrent).run(stream, extended).await;
        }
    }

    async fn dial(self: Arc<Self>, torrent: Arc<Torrent>, to: SocketAddrV4) -> Error {
        let opened = timeout(Duration::from_secs(12), async {
            let mut stream = self
                .dht
                .link
                .connect(to)
                .await
                .map_err(|_| Error::Network)?;
            send_handshake(&mut stream, &torrent.hash, &self.id).await?;
            let hello = read_handshake(&mut stream).await?;
            if hello.hash != torrent.hash || hello.id == self.id {
                return Err(Error::Peer);
            }
            Ok((stream, hello.extended))
        })
        .await;
        match opened {
            Ok(Ok((stream, extended))) => Session::new(self, torrent).run(stream, extended).await,
            Ok(Err(error)) => error,
            Err(_) => Error::Network,
        }
    }
}

async fn accept(shared: Arc<Shared>, listener: TcpListener) {
    // Dropping the set with this task closes every incoming connection.
    let mut sessions = JoinSet::new();
    loop {
        tokio::select! {
            _ = sessions.join_next(), if !sessions.is_empty() => {}
            incoming = listener.accept() => match incoming {
                Ok((stream, _)) if sessions.len() < MAX_INCOMING => {
                    sessions.spawn(shared.clone().serve(stream));
                }
                Ok(_) => {}
                Err(_) => sleep(Duration::from_secs(1)).await,
            }
        }
    }
}

async fn announce(shared: Arc<Shared>) {
    loop {
        let hashes: Vec<Hash> = shared.torrents().keys().copied().collect();
        for hash in hashes {
            let _ = timeout(
                Duration::from_secs(60),
                shared.dht.peers(&hash, shared.port),
            )
            .await;
        }
        sleep(ANNOUNCE).await;
    }
}

/// Owns one listener and the packages being shared. Dropping it stops everything.
pub struct Client {
    shared: Arc<Shared>,
    accept: AbortHandle,
    announce: Mutex<Option<AbortHandle>>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.accept.abort();
        self.announce_again(false);
    }
}

impl Client {
    /// Must be called inside a Tokio runtime.
    pub fn new(options: Options) -> Result<Self, Error> {
        let listener = options
            .link
            .listen(options.port)
            .or_else(|_| options.link.listen(0))
            .map_err(|_| Error::Network)?;
        let mut id: Hash = crate::random()?;
        id[..8].copy_from_slice(b"-RS0100-");
        let shared = Arc::new(Shared {
            id,
            port: listener.local_addr().map_err(|_| Error::Network)?.port(),
            dht: Dht {
                link: options.link,
                bootstrap: options.bootstrap,
                known: Mutex::default(),
            },
            upload: options.upload,
            next_upload: Mutex::new(Instant::now()),
            torrents: Mutex::default(),
            peers: AtomicUsize::new(0),
            uploaded: AtomicU64::new(0),
        });
        Ok(Self {
            accept: tokio::spawn(accept(shared.clone(), listener)).abort_handle(),
            announce: Mutex::default(),
            shared,
        })
    }

    fn announce_again(&self, run: bool) {
        let next = run.then(|| tokio::spawn(announce(self.shared.clone())).abort_handle());
        let mut current = self.announce.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(old) = std::mem::replace(&mut *current, next) {
            old.abort();
        }
    }

    pub fn port(&self) -> u16 {
        self.shared.port
    }

    /// Connected peers and bytes uploaded so far.
    pub fn stats(&self) -> (usize, u64) {
        (
            self.shared.peers.load(Ordering::Relaxed),
            self.shared.uploaded.load(Ordering::Relaxed),
        )
    }

    /// Shares a complete, already verified package.
    pub fn seed(&self, info: Arc<Info>, file: Arc<dyn Storage>) {
        let torrent = Torrent::complete(info, file);
        self.shared
            .torrents()
            .insert(torrent.hash, Arc::new(torrent));
        self.announce_again(true);
    }

    /// Stops sharing a package; open connections end with their next request.
    pub fn remove(&self, hash: &Hash) {
        self.shared.torrents().remove(hash);
    }

    /// Finds the newest signed value for a key and stores it again.
    pub async fn feed(
        &self,
        key: &[u8; 32],
        channel: &str,
        held: Option<Item>,
    ) -> Result<Option<Item>, Error> {
        self.shared.dht.item(key, channel, held).await
    }

    /// Fetches a package of a known length. `hints` are extra peer addresses.
    /// `done` counts verified bytes. The caller must verify the result.
    pub async fn download(
        &self,
        hash: Hash,
        length: u64,
        file: Arc<dyn Storage>,
        hints: &[SocketAddrV4],
        done: Arc<AtomicU64>,
    ) -> Result<(), Error> {
        if length == 0 || length > MAX_LENGTH {
            return Err(Error::Invalid);
        }
        struct Active<'a>(&'a Shared, Hash);
        impl Drop for Active<'_> {
            fn drop(&mut self) {
                self.0.torrents().remove(&self.1);
            }
        }
        let torrent = Arc::new(Torrent::wanted(hash, length, file, done));
        if self.shared.torrents().contains_key(&hash) {
            return Err(Error::Invalid);
        }
        self.shared.torrents().insert(hash, torrent.clone());
        let _active = Active(&self.shared, hash);

        let mut sessions = JoinSet::new();
        let mut waiting: VecDeque<SocketAddrV4> = hints.iter().copied().collect();
        let mut seen: HashSet<SocketAddrV4> = hints.iter().copied().collect();
        let mut banned = HashSet::new();
        let search = async |delay: Duration| {
            sleep(delay).await;
            timeout(
                Duration::from_secs(60),
                self.shared.dht.peers(&hash, self.shared.port),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
        };
        let mut delay = Duration::from_secs(20);
        let mut looking = Box::pin(search(Duration::ZERO));
        loop {
            if let Some(outcome) = torrent.outcome() {
                return outcome;
            }
            while sessions.len() < MAX_OUTGOING {
                let Some(to) = waiting.pop_front() else { break };
                let dial = self.shared.clone().dial(torrent.clone(), to);
                sessions.spawn(async move { (to, dial.await) });
            }
            tokio::select! {
                _ = torrent.finished.notified() => {}
                Some(ended) = sessions.join_next() => {
                    if let Ok((peer, error)) = ended {
                        seen.remove(&peer); // a later lookup may offer it again
                        if error == Error::Peer {
                            banned.insert(peer);
                        }
                    }
                }
                peers = &mut looking => {
                    for peer in peers.into_iter().chain(hints.iter().copied()) {
                        if !banned.contains(&peer) && waiting.len() < 100 && seen.insert(peer) {
                            waiting.push_back(peer);
                        }
                    }
                    looking = Box::pin(search(delay));
                    delay = (delay * 2).min(Duration::from_secs(300));
                }
            }
        }
    }
}
