// SPDX-License-Identifier: AGPL-3.0-only
//! Read-only DHT client (BEP 5, 43 and 44): it asks and stores, answers no
//! queries and is never added to other nodes' tables.
use crate::{
    bencode::{decode, dict, Dict, Value},
    sha1, Error, Hash, Link,
};
use ring::signature::{UnparsedPublicKey, ED25519};
use std::{
    collections::{HashMap, HashSet},
    net::{SocketAddr, SocketAddrV4},
    sync::Mutex,
    time::Duration,
};
use tokio::{
    net::UdpSocket,
    time::{timeout_at, Instant},
};

const QUERY_WAIT: Duration = Duration::from_millis(2500);
const WIDTH: usize = 8;
const MAX_QUERIES: usize = 160;
const MAX_VALUE: usize = 1000;

/// A signed mutable value (BEP 44). Any holder may store it again unchanged;
/// only the release key can create one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub key: [u8; 32],
    /// The public name of this value under the key, `salt` in BEP 44.
    pub channel: String,
    pub seq: i64,
    pub signature: [u8; 64],
    pub value: Vec<u8>,
}

impl Item {
    pub fn verify(&self) -> bool {
        if self.channel.is_empty()
            || self.channel.len() > 64
            || self.seq < 0
            || self.value.is_empty()
            || self.value.len() > MAX_VALUE
            || decode(&self.value).is_none()
        {
            return false;
        }
        let mut signed = b"4:salt".to_vec();
        signed.extend(Value::from(self.channel.as_str()).encode());
        signed.extend(format!("3:seqi{}e1:v", self.seq).bytes());
        signed.extend(&self.value);
        UnparsedPublicKey::new(&ED25519, &self.key)
            .verify(&signed, &self.signature)
            .is_ok()
    }

    /// Reads the feed file published beside a release.
    pub fn parse(bytes: &[u8], key: &[u8; 32], channel: &str) -> Option<Self> {
        let value = decode(bytes)?;
        let item = Self {
            key: *key,
            channel: channel.into(),
            seq: value.int("seq")?,
            signature: value.bytes("sig")?.try_into().ok()?,
            value: value.bytes("v")?.into(),
        };
        (value.bytes("k")? == key && value.bytes("salt")? == channel.as_bytes() && item.verify())
            .then_some(item)
    }

    fn target(key: &[u8; 32], channel: &str) -> Hash {
        sha1(&[key.as_slice(), channel.as_bytes()].concat())
    }
}

struct Exchange {
    socket: UdpSocket,
    id: Hash,
    pending: HashMap<[u8; 4], (SocketAddrV4, Instant)>,
}

impl Exchange {
    fn new(link: &Link) -> Result<Self, Error> {
        Ok(Self {
            socket: link.udp().map_err(|_| Error::Network)?,
            id: crate::random()?,
            pending: HashMap::new(),
        })
    }

    async fn send(&mut self, to: SocketAddrV4, method: &str, mut args: Dict) -> Result<(), Error> {
        let tid: [u8; 4] = crate::random()?;
        args.insert(b"id".to_vec(), self.id.as_slice().into());
        let packet = Value::from(dict([
            ("a", args.into()),
            ("q", method.into()),
            ("ro", 1.into()),
            ("t", tid.as_slice().into()),
            ("y", "q".into()),
        ]))
        .encode();
        self.pending.insert(tid, (to, Instant::now() + QUERY_WAIT));
        // A failed send simply expires like an unanswered one.
        let _ = self.socket.send_to(&packet, to).await;
        Ok(())
    }

    /// The next answer, or `None` for a query that failed or expired.
    async fn next(&mut self) -> Option<(SocketAddrV4, Value)> {
        let mut packet = [0; 4096];
        loop {
            let (tid, expires) = self
                .pending
                .iter()
                .map(|(tid, (_, at))| (*tid, *at))
                .min_by_key(|(_, at)| *at)?;
            let Ok(received) = timeout_at(expires, self.socket.recv_from(&mut packet)).await else {
                self.pending.remove(&tid);
                return None;
            };
            let Ok((size, SocketAddr::V4(from))) = received else {
                continue;
            };
            let Some(mut reply) = decode(&packet[..size]) else {
                continue;
            };
            let Some(tid) = reply
                .bytes("t")
                .and_then(|t| <[u8; 4]>::try_from(t).ok())
                .filter(|tid| self.pending.get(tid).is_some_and(|(to, _)| *to == from))
            else {
                continue;
            };
            let answered = reply.bytes("y") == Some(b"r");
            self.pending.remove(&tid);
            let body = match &mut reply {
                Value::Dict(entries) if answered => entries.remove(b"r".as_slice()),
                _ => None,
            };
            return body
                .filter(|body| matches!(body, Value::Dict(_)))
                .map(|body| (from, body));
        }
    }
}

struct Answer {
    id: Hash,
    address: SocketAddrV4,
    token: Option<Vec<u8>>,
}

fn distance(a: &Hash, b: &Hash) -> Hash {
    std::array::from_fn(|i| a[i] ^ b[i])
}

pub(crate) fn compact(bytes: &[u8]) -> Option<SocketAddrV4> {
    let b: &[u8; 6] = bytes.try_into().ok()?;
    Some(SocketAddrV4::new(
        [b[0], b[1], b[2], b[3]].into(),
        u16::from_be_bytes([b[4], b[5]]),
    ))
}

pub(crate) struct Dht {
    pub link: Link,
    pub bootstrap: Vec<SocketAddrV4>,
    pub known: Mutex<Vec<SocketAddrV4>>,
}

impl Dht {
    /// Walks towards `target`, reporting every answer, and returns the closest
    /// nodes that answered for a following announce or put.
    async fn lookup(
        &self,
        target: &Hash,
        method: &str,
        args: Dict,
        mut each: impl FnMut(&Value),
    ) -> Result<(Exchange, Vec<Answer>), Error> {
        struct Candidate {
            address: SocketAddrV4,
            distance: Option<Hash>,
            asked: bool,
        }
        let mut exchange = Exchange::new(&self.link)?;
        let mut seen = HashSet::new();
        let mut queue: Vec<Candidate> = Vec::new();
        let mut add = |queue: &mut Vec<Candidate>, address, distance| {
            if seen.len() < 1000 && self.link.usable(&address) && seen.insert(address) {
                queue.push(Candidate {
                    address,
                    distance,
                    asked: false,
                });
            }
        };
        let mut start = self
            .known
            .lock()
            .map(|known| known.clone())
            .unwrap_or_default();
        if start.len() < 8 {
            start.extend(&self.bootstrap);
        }
        for address in start {
            add(&mut queue, address, None);
        }
        let mut good: Vec<Answer> = Vec::new();
        let mut asked = 0;
        loop {
            // Entries without a known id, the starting points, come first.
            queue.sort_by_key(|c| c.distance);
            // Stop once the eight closest known nodes have all answered.
            let far = (good.len() >= 8).then(|| distance(&good[7].id, target));
            for candidate in queue.iter_mut().filter(|c| !c.asked) {
                if exchange.pending.len() >= WIDTH
                    || asked >= MAX_QUERIES
                    || far.is_some_and(|far| candidate.distance.is_some_and(|d| d >= far))
                {
                    break;
                }
                candidate.asked = true;
                asked += 1;
                exchange
                    .send(candidate.address, method, args.clone())
                    .await?;
            }
            if exchange.pending.is_empty() {
                break;
            }
            let Some((address, body)) = exchange.next().await else {
                continue;
            };
            let Some(id) = body.bytes("id").and_then(|id| Hash::try_from(id).ok()) else {
                continue;
            };
            each(&body);
            good.push(Answer {
                id,
                address,
                token: body
                    .bytes("token")
                    .filter(|token| token.len() <= 128)
                    .map(Into::into),
            });
            good.sort_by_key(|answer| distance(&answer.id, target));
            good.truncate(16);
            for node in body
                .bytes("nodes")
                .unwrap_or_default()
                .as_chunks::<26>()
                .0
                .iter()
                .take(16)
            {
                if let (Ok(id), Some(address)) = (Hash::try_from(&node[..20]), compact(&node[20..]))
                {
                    add(&mut queue, address, Some(distance(&id, target)));
                }
            }
        }
        if good.is_empty() {
            return Err(Error::Network);
        }
        good.truncate(8);
        if let Ok(mut known) = self.known.lock() {
            known.extend(good.iter().map(|answer| answer.address));
            let extra = known.len().saturating_sub(32);
            known.drain(..extra);
        }
        Ok((exchange, good))
    }

    async fn store(exchange: &mut Exchange, nodes: Vec<Answer>, method: &str, args: Dict) {
        for node in nodes {
            if let Some(token) = node.token {
                let mut args = args.clone();
                args.insert(b"token".to_vec(), token.as_slice().into());
                if exchange.send(node.address, method, args).await.is_err() {
                    return;
                }
            }
        }
        while !exchange.pending.is_empty() {
            let _ = exchange.next().await;
        }
    }

    /// Finds holders of a torrent and announces this one.
    pub async fn peers(&self, hash: &Hash, port: u16) -> Result<HashSet<SocketAddrV4>, Error> {
        let mut found = HashSet::new();
        let args = dict([("info_hash", hash.as_slice().into())]);
        let (mut exchange, nearest) = self
            .lookup(hash, "get_peers", args.clone(), |body| {
                for value in body.list("values").unwrap_or_default() {
                    if let Value::Bytes(bytes) = value {
                        if let Some(peer) = compact(bytes) {
                            if found.len() < 200 && self.link.usable(&peer) {
                                found.insert(peer);
                            }
                        }
                    }
                }
            })
            .await?;
        let mut args = args;
        args.insert(b"port".to_vec(), i64::from(port).into());
        args.insert(b"implied_port".to_vec(), 0.into());
        Self::store(&mut exchange, nearest, "announce_peer", args).await;
        Ok(found)
    }

    /// Finds the newest correctly signed value and stores it again, so that it
    /// outlives its original publisher.
    pub async fn item(
        &self,
        key: &[u8; 32],
        channel: &str,
        held: Option<Item>,
    ) -> Result<Option<Item>, Error> {
        let target = Item::target(key, channel);
        let mut best = held;
        let args = dict([("target", target.as_slice().into())]);
        let (mut exchange, nearest) = self
            .lookup(&target, "get", args, |body| {
                let item = (|| {
                    (body.bytes("k")? == key).then_some(())?;
                    Some(Item {
                        key: *key,
                        channel: channel.into(),
                        seq: body.int("seq")?,
                        signature: body.bytes("sig")?.try_into().ok()?,
                        // Encoding the decoded value again restores the signed bytes.
                        value: body.get("v")?.encode(),
                    })
                })();
                if let Some(item) = item {
                    if best.as_ref().is_none_or(|best| item.seq > best.seq) && item.verify() {
                        best = Some(item);
                    }
                }
            })
            .await?;
        if let Some(item) = &best {
            let value = decode(&item.value).ok_or(Error::Invalid)?;
            let args = dict([
                ("k", key.as_slice().into()),
                ("salt", channel.into()),
                ("seq", item.seq.into()),
                ("sig", item.signature.as_slice().into()),
                ("v", value),
            ]);
            Self::store(&mut exchange, nearest, "put", args).await;
        }
        Ok(best)
    }
}
