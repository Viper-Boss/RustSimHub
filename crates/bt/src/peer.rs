// SPDX-License-Identifier: AGPL-3.0-only
//! One peer connection, driven by a single task in both directions.
use crate::{
    bencode::{decode_prefix, dict, Value},
    sha1,
    swarm::Shared,
    torrent::{Info, Storage, BLOCK, MAX_INFO, MAX_LENGTH, PIECE},
    Error, Hash,
};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::Notify,
    time::{sleep_until, Instant},
};

const PROTOCOL: &[u8; 20] = b"\x13BitTorrent protocol";
const PIPELINE: usize = 16;
const PEER_IDLE: Duration = Duration::from_secs(40);
const METADATA: u8 = 1;
const MAX_MESSAGE: usize = BLOCK + 1024;
const MAX_QUEUE: usize = 256;
const MAX_PIECES: usize = (MAX_LENGTH as usize).div_ceil(PIECE);

const CHOKE: u8 = 0;
const UNCHOKE: u8 = 1;
const INTERESTED: u8 = 2;
const HAVE: u8 = 4;
const BITFIELD: u8 = 5;
const REQUEST: u8 = 6;
const BLOCK_DATA: u8 = 7;
const EXTENDED: u8 = 20;

pub(crate) struct Handshake {
    pub hash: Hash,
    pub id: Hash,
    pub extended: bool,
}

pub(crate) async fn read_handshake(stream: &mut TcpStream) -> Result<Handshake, Error> {
    let mut b = [0; 68];
    stream
        .read_exact(&mut b)
        .await
        .map_err(|_| Error::Network)?;
    if b[..20] != PROTOCOL[..] {
        return Err(Error::Peer);
    }
    Ok(Handshake {
        hash: b[28..48].try_into().map_err(|_| Error::Peer)?,
        id: b[48..].try_into().map_err(|_| Error::Peer)?,
        extended: b[25] & 0x10 != 0,
    })
}

pub(crate) async fn send_handshake(
    stream: &mut TcpStream,
    hash: &Hash,
    id: &Hash,
) -> Result<(), Error> {
    let hello = [PROTOCOL.as_slice(), &[0, 0, 0, 0, 0, 0x10, 0, 0], hash, id].concat();
    stream.write_all(&hello).await.map_err(|_| Error::Network)
}

struct State {
    info: Option<Arc<Info>>,
    have: Vec<bool>,
    claimed: Vec<u8>,
    left: usize,
    failure: Option<Error>,
}

/// The shared state of one package, downloading or complete.
pub(crate) struct Torrent {
    pub hash: Hash,
    length: u64,
    file: Arc<dyn Storage>,
    state: Mutex<State>,
    pub finished: Notify,
    done: Arc<AtomicU64>,
}

impl Torrent {
    pub fn wanted(hash: Hash, length: u64, file: Arc<dyn Storage>, done: Arc<AtomicU64>) -> Self {
        Self {
            hash,
            length,
            file,
            done,
            finished: Notify::new(),
            state: Mutex::new(State {
                info: None,
                have: Vec::new(),
                claimed: Vec::new(),
                left: 0,
                failure: None,
            }),
        }
    }

    pub fn complete(info: Arc<Info>, file: Arc<dyn Storage>) -> Self {
        let mut torrent = Self::wanted(info.hash(), info.length, file, Arc::default());
        torrent.state = Mutex::new(State {
            have: vec![true; info.pieces.len()],
            claimed: vec![0; info.pieces.len()],
            left: 0,
            failure: None,
            info: Some(info),
        });
        torrent
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn info(&self) -> Option<Arc<Info>> {
        self.state().info.clone()
    }

    pub fn outcome(&self) -> Option<Result<(), Error>> {
        let state = self.state();
        match state.failure {
            Some(error) => Some(Err(error)),
            None => (state.info.is_some() && state.left == 0).then_some(Ok(())),
        }
    }

    fn fail(&self, state: &mut State, error: Error) -> Error {
        state.failure.get_or_insert(error);
        self.finished.notify_one();
        error
    }

    fn set_info(&self, raw: &[u8]) -> Result<(), Error> {
        let info = Info::parse(raw, &self.hash).ok_or(Error::Peer)?;
        let mut state = self.state();
        if state.info.is_some() {
            return Ok(());
        }
        if info.length != self.length {
            // The hash is right, but this is not what the release described.
            return Err(self.fail(&mut state, Error::Invalid));
        }
        state.left = info.pieces.len();
        state.have = vec![false; state.left];
        state.claimed = vec![0; state.left];
        state.info = Some(Arc::new(info));
        Ok(())
    }

    fn bitfield(&self) -> Option<Vec<u8>> {
        let state = self.state();
        state.have.contains(&true).then(|| {
            let mut out = vec![0; state.have.len().div_ceil(8)];
            for (i, _) in state.have.iter().enumerate().filter(|(_, have)| **have) {
                out[i / 8] |= 0x80 >> (i % 8);
            }
            out
        })
    }

    /// Prefers a piece nobody is fetching. Near the end the same piece may be
    /// fetched twice, so one stalled peer cannot hold up the download.
    fn claim(&self, offered: &[bool]) -> Option<(usize, usize)> {
        let mut state = self.state();
        let best = (0..state.have.len().min(offered.len()))
            .filter(|i| !state.have[*i] && offered[*i] && state.claimed[*i] <= 2)
            .min_by_key(|i| state.claimed[*i])?;
        state.claimed[best] += 1;
        let size = state.info.as_ref()?.piece_size(best);
        Some((best, size))
    }

    fn release(&self, index: usize) {
        if let Some(claims) = self.state().claimed.get_mut(index) {
            *claims = claims.saturating_sub(1);
        }
    }

    fn save(&self, index: usize, data: &[u8]) -> Result<(), Error> {
        let mut state = self.state();
        let info = state.info.clone().ok_or(Error::Peer)?;
        if sha1(data) != info.pieces[index] {
            return Err(Error::Peer);
        }
        if state.have[index] || state.failure.is_some() {
            return Ok(());
        }
        if self.file.write_at(data, (index * PIECE) as u64).is_err() {
            return Err(self.fail(&mut state, Error::Storage));
        }
        state.have[index] = true;
        state.left -= 1;
        self.done.fetch_add(data.len() as u64, Ordering::Relaxed);
        if state.left == 0 {
            self.finished.notify_one();
        }
        Ok(())
    }

    fn holds(&self, index: usize, begin: usize, size: usize) -> bool {
        let state = self.state();
        state.have.get(index) == Some(&true)
            && state
                .info
                .as_ref()
                .is_some_and(|info| begin + size <= info.piece_size(index))
    }
}

/// An encoded message, or a block that is read only when its turn comes, so
/// that queued requests cost no memory.
enum Outgoing {
    Message(Vec<u8>),
    Block {
        index: usize,
        begin: usize,
        size: usize,
    },
}

struct Fetch {
    index: usize,
    data: Vec<u8>,
    received: Vec<bool>,
    requested: usize,
}

pub(crate) struct Session {
    shared: Arc<Shared>,
    torrent: Arc<Torrent>,
    out: VecDeque<Outgoing>,
    have: Vec<bool>,
    unchoked: bool,
    their_id: u8,
    info_size: usize,
    info_parts: Vec<Option<Vec<u8>>>,
    fetch: Option<Fetch>,
    inflight: usize,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.peers.fetch_sub(1, Ordering::Relaxed);
        self.forget();
    }
}

fn word(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .take(4)
        .fold(0, |value, byte| value << 8 | usize::from(*byte))
}

impl Session {
    pub fn new(shared: Arc<Shared>, torrent: Arc<Torrent>) -> Self {
        shared.peers.fetch_add(1, Ordering::Relaxed);
        Self {
            shared,
            torrent,
            out: VecDeque::new(),
            have: Vec::new(),
            unchoked: false,
            their_id: 0,
            info_size: 0,
            info_parts: Vec::new(),
            fetch: None,
            inflight: 0,
        }
    }

    fn forget(&mut self) {
        if let Some(fetch) = self.fetch.take() {
            self.torrent.release(fetch.index);
        }
    }

    fn queue(&mut self, message: Outgoing) -> Result<(), Error> {
        // A peer that does not drain its own requests is dropped.
        if self.out.len() >= MAX_QUEUE {
            return Err(Error::Peer);
        }
        self.out.push_back(message);
        Ok(())
    }

    fn send(&mut self, kind: u8, payload: &[u8]) -> Result<(), Error> {
        let mut message = (1 + payload.len() as u32).to_be_bytes().to_vec();
        message.push(kind);
        message.extend_from_slice(payload);
        self.queue(Outgoing::Message(message))
    }

    fn extension(&mut self, id: u8, header: Value, tail: &[u8]) -> Result<(), Error> {
        let payload = [&[id], header.encode().as_slice(), tail].concat();
        self.send(EXTENDED, &payload)
    }

    /// Runs until the connection stops being useful. Reads and writes share one
    /// task, so a peer costs two small buffers and nothing else.
    pub async fn run(mut self, mut stream: TcpStream, extended: bool) -> Error {
        match self.drive(&mut stream, extended).await {
            Ok(never) => match never {},
            Err(error) => error,
        }
    }

    async fn drive(
        &mut self,
        stream: &mut TcpStream,
        extended: bool,
    ) -> Result<std::convert::Infallible, Error> {
        if extended {
            let mut hello = dict([
                (
                    "m",
                    dict([("ut_metadata", i64::from(METADATA).into())]).into(),
                ),
                ("reqq", 200.into()),
                ("v", "RustSimHub".into()),
            ]);
            if let Some(info) = self.torrent.info() {
                hello.insert(b"metadata_size".to_vec(), (info.raw.len() as i64).into());
            }
            self.extension(0, hello.into(), &[])?;
        } else if self.torrent.info().is_none() {
            return Err(Error::Useless);
        }
        if let Some(field) = self.torrent.bitfield() {
            self.send(BITFIELD, &field)?;
        }
        self.send(UNCHOKE, &[])?;
        self.send(INTERESTED, &[])?;

        let (mut reader, mut writer) = stream.split();
        let mut input = Vec::with_capacity(BLOCK * 2);
        let mut writing: Vec<u8> = Vec::new();
        let mut written = 0;
        let mut block: Option<(Instant, usize, usize, usize)> = None;
        let start = Instant::now();
        let (mut useful, mut heard, mut sent) = (start, start, start);
        loop {
            let mut used = 0;
            while let Some(length) = input[used..].get(..4).map(word) {
                if length > MAX_MESSAGE {
                    return Err(Error::Peer);
                }
                let Some(body) = input.get(used + 4..used + 4 + length) else {
                    break;
                };
                if let Some((kind, body)) = body.split_first() {
                    if self.handle(*kind, body)? {
                        useful = Instant::now();
                    }
                }
                used += 4 + length;
            }
            input.drain(..used);
            self.ask()?;
            let complete = self.torrent.outcome().is_some();
            if complete && self.seeder() {
                return Err(Error::Useless);
            }
            if writing.is_empty() && block.is_none() {
                match self.out.pop_front() {
                    Some(Outgoing::Message(message)) => writing = message,
                    Some(Outgoing::Block { index, begin, size }) => {
                        block = Some((self.shared.upload_slot(size), index, begin, size));
                    }
                    None => {}
                }
                if !writing.is_empty() {
                    sent = Instant::now();
                }
            }
            let silent = if complete { 3 } else { 1 };
            let mut deadline = (heard + PEER_IDLE * silent).min(useful + PEER_IDLE * 2);
            if !writing.is_empty() {
                deadline = deadline.min(sent + PEER_IDLE);
            }
            tokio::select! {
                read = reader.read_buf(&mut input) => match read {
                    Ok(size) if size > 0 => heard = Instant::now(),
                    _ => return Err(Error::Network),
                },
                write = writer.write(&writing[written..]), if !writing.is_empty() => {
                    written += write.map_err(|_| Error::Network)?;
                    if written == writing.len() {
                        writing.clear();
                        written = 0;
                    }
                }
                _ = sleep_until(block.map_or(deadline, |b| b.0)), if block.is_some() => {
                    if let Some((_, index, begin, size)) = block.take() {
                        writing = (9 + size as u32).to_be_bytes().to_vec();
                        writing.push(BLOCK_DATA);
                        writing.extend((index as u32).to_be_bytes());
                        writing.extend((begin as u32).to_be_bytes());
                        writing.resize(13 + size, 0);
                        self.torrent
                            .file
                            .read_at(&mut writing[13..], (index * PIECE + begin) as u64)
                            .map_err(|_| Error::Storage)?;
                        self.shared.uploaded.fetch_add(size as u64, Ordering::Relaxed);
                        sent = Instant::now();
                    }
                }
                _ = sleep_until(deadline) => return Err(Error::Useless),
            }
        }
    }

    /// Handles one message and reports whether it was useful to either side.
    fn handle(&mut self, kind: u8, body: &[u8]) -> Result<bool, Error> {
        match kind {
            CHOKE => {
                self.unchoked = false;
                self.inflight = 0;
                self.forget();
            }
            UNCHOKE => self.unchoked = true,
            HAVE if body.len() == 4 && word(body) < MAX_PIECES => self.mark(word(body)),
            HAVE => return Err(Error::Peer),
            BITFIELD => {
                if body.len() > MAX_PIECES.div_ceil(8) {
                    return Err(Error::Peer);
                }
                for i in (0..body.len() * 8).filter(|i| body[i / 8] & (0x80 >> (i % 8)) != 0) {
                    self.mark(i);
                }
            }
            REQUEST => {
                if body.len() != 12 {
                    return Err(Error::Peer);
                }
                let (index, begin, size) = (word(body), word(&body[4..]), word(&body[8..]));
                if !(1..=BLOCK).contains(&size)
                    || begin > PIECE
                    || !self.torrent.holds(index, begin, size)
                {
                    return Err(Error::Peer);
                }
                self.queue(Outgoing::Block { index, begin, size })?;
                return Ok(true);
            }
            BLOCK_DATA if body.len() > 8 => {
                return self.block(word(body), word(&body[4..]), &body[8..])
            }
            EXTENDED if !body.is_empty() => return self.extended(body[0], &body[1..]),
            BLOCK_DATA | EXTENDED => return Err(Error::Peer),
            _ => {}
        }
        Ok(false)
    }

    fn mark(&mut self, index: usize) {
        if self.have.len() <= index {
            self.have.resize(index + 1, false);
        }
        self.have[index] = true;
    }

    fn seeder(&self) -> bool {
        self.torrent.info().is_some_and(|info| {
            self.have
                .get(..info.pieces.len())
                .is_some_and(|have| have.iter().all(|have| *have))
        })
    }

    fn extended(&mut self, id: u8, body: &[u8]) -> Result<bool, Error> {
        let (value, rest) = decode_prefix(body).ok_or(Error::Peer)?;
        let info = self.torrent.info();
        if id == 0 {
            let number = value
                .get("m")
                .and_then(|m| m.int("ut_metadata"))
                .unwrap_or(0);
            self.their_id = u8::try_from(number).map_err(|_| Error::Peer)?;
            if info.is_none() {
                self.info_size = value
                    .int("metadata_size")
                    .and_then(|size| usize::try_from(size).ok())
                    .filter(|size| (1..=MAX_INFO).contains(size) && self.their_id != 0)
                    .ok_or(Error::Useless)?;
                let parts = self.info_size.div_ceil(BLOCK);
                self.info_parts = vec![None; parts];
                for part in 0..parts as i64 {
                    let ask = dict([("msg_type", 0.into()), ("piece", part.into())]);
                    self.extension(self.their_id, ask.into(), &[])?;
                }
            }
            return Ok(true);
        }
        if id != METADATA {
            return Ok(false);
        }
        let (kind, part) = value
            .int("msg_type")
            .zip(value.int("piece"))
            .ok_or(Error::Peer)?;
        let at = usize::try_from(part)
            .ok()
            .filter(|part| *part < MAX_INFO / BLOCK)
            .ok_or(Error::Peer)?;
        match (kind, info) {
            (0, _) if self.their_id == 0 => {}
            (0, info) => {
                let raw = info.as_ref().map_or(&[][..], |info| &info.raw);
                let chunk = raw.chunks(BLOCK).nth(at);
                let mut header = dict([
                    ("msg_type", if chunk.is_some() { 1 } else { 2 }.into()),
                    ("piece", part.into()),
                ]);
                if chunk.is_some() {
                    header.insert(b"total_size".to_vec(), (raw.len() as i64).into());
                }
                self.extension(self.their_id, header.into(), chunk.unwrap_or_default())?;
                return Ok(chunk.is_some());
            }
            (1, None) => {
                if let Some(slot) = self.info_parts.get_mut(at) {
                    *slot = Some(rest.into());
                }
                if let Some(parts) = self.info_parts.iter().cloned().collect::<Option<Vec<_>>>() {
                    self.torrent.set_info(&parts.concat())?;
                    self.info_parts.clear();
                }
                return Ok(true);
            }
            (2, None) => return Err(Error::Useless),
            _ => {}
        }
        Ok(false)
    }

    fn block(&mut self, index: usize, begin: usize, data: &[u8]) -> Result<bool, Error> {
        self.inflight = self.inflight.saturating_sub(1);
        let Some(fetch) = self.fetch.as_mut().filter(|fetch| {
            fetch.index == index
                && begin.is_multiple_of(BLOCK)
                && fetch.received.get(begin / BLOCK) == Some(&false)
        }) else {
            return Ok(false); // a late answer after a choke
        };
        if data.len() != BLOCK.min(fetch.data.len() - begin) {
            return Err(Error::Peer);
        }
        fetch.data[begin..begin + data.len()].copy_from_slice(data);
        fetch.received[begin / BLOCK] = true;
        if fetch.received.iter().all(|received| *received) {
            let result = self.torrent.save(index, &fetch.data);
            self.forget();
            result?;
        }
        Ok(true)
    }

    /// Keeps a bounded number of block requests outstanding for one piece.
    fn ask(&mut self) -> Result<(), Error> {
        if !self.unchoked || self.torrent.info().is_none() || self.torrent.outcome().is_some() {
            return Ok(());
        }
        if self.fetch.is_none() {
            let Some((index, size)) = self.torrent.claim(&self.have) else {
                return Ok(());
            };
            self.fetch = Some(Fetch {
                index,
                data: vec![0; size],
                received: vec![false; size.div_ceil(BLOCK)],
                requested: 0,
            });
        }
        while self.inflight < PIPELINE {
            let Some(fetch) = self
                .fetch
                .as_mut()
                .filter(|fetch| fetch.requested < fetch.data.len())
            else {
                break;
            };
            let size = BLOCK.min(fetch.data.len() - fetch.requested);
            let request = [fetch.index, fetch.requested, size]
                .map(|v| (v as u32).to_be_bytes())
                .concat();
            fetch.requested += size;
            self.inflight += 1;
            self.send(REQUEST, &request)?;
        }
        Ok(())
    }
}
