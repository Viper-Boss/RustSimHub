// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::bencode::{decode, dict, Value};
use ring::signature::{Ed25519KeyPair, KeyPair};
use std::{
    collections::HashMap,
    fs::File,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::time::timeout;

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;

struct Memory(Vec<u8>);
impl Storage for Memory {
    fn read_at(&self, bytes: &mut [u8], at: u64) -> io::Result<()> {
        let at = at as usize;
        bytes.copy_from_slice(
            self.0
                .get(at..at + bytes.len())
                .ok_or(io::ErrorKind::UnexpectedEof)?,
        );
        Ok(())
    }
}

fn link() -> Link {
    Link {
        source: LOCAL,
        interface: None,
        local: true,
    }
}

fn client(bootstrap: Vec<SocketAddrV4>, upload: u64) -> Client {
    Client::new(Options {
        link: link(),
        port: 0,
        upload,
        bootstrap,
    })
    .unwrap()
}

fn package(size: usize) -> Vec<u8> {
    (0..size as u32)
        .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
        .collect()
}

fn signed(seed: u8, channel: &str, seq: i64, value: Value) -> Item {
    let pair = Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap();
    let value = value.encode();
    let message = [
        format!("4:salt{}:{channel}3:seqi{seq}e1:v", channel.len()).as_bytes(),
        &value,
    ]
    .concat();
    Item {
        key: pair.public_key().as_ref().try_into().unwrap(),
        channel: channel.into(),
        seq,
        signature: pair.sign(&message).as_ref().try_into().unwrap(),
        value,
    }
}

#[derive(Default)]
struct Node {
    peers: HashMap<Vec<u8>, Vec<Vec<u8>>>,
    item: Option<Value>,
}

/// One DHT node that stores what it is given.
fn node() -> (SocketAddrV4, Arc<Mutex<Node>>) {
    let socket = link().udp().unwrap();
    let std::net::SocketAddr::V4(address) = socket.local_addr().unwrap() else {
        panic!()
    };
    let state = Arc::new(Mutex::new(Node::default()));
    let shared = state.clone();
    tokio::spawn(async move {
        let mut packet = [0; 4096];
        loop {
            let (size, from) = socket.recv_from(&mut packet).await.unwrap();
            let query = decode(&packet[..size]).unwrap();
            assert_eq!(query.int("ro"), Some(1));
            let args = query.get("a").unwrap();
            let mut reply = dict([("id", [7u8; 20].as_slice().into()), ("token", "t".into())]);
            {
                let mut node = shared.lock().unwrap();
                match query.bytes("q").unwrap() {
                    b"get_peers" => {
                        let hash = args.bytes("info_hash").unwrap();
                        let found = node.peers.get(hash).cloned().unwrap_or_default();
                        let found = found.iter().map(|p| p.as_slice().into()).collect();
                        reply.insert(b"values".to_vec(), Value::List(found));
                    }
                    b"announce_peer" => {
                        assert_eq!(args.bytes("token"), Some(&b"t"[..]));
                        let mut peer = LOCAL.octets().to_vec();
                        peer.extend((args.int("port").unwrap() as u16).to_be_bytes());
                        let hash = args.bytes("info_hash").unwrap().to_vec();
                        node.peers.entry(hash).or_default().push(peer);
                    }
                    b"get" => {
                        if let Some(item) = &node.item {
                            for key in ["k", "seq", "sig", "v"] {
                                reply.insert(key.into(), item.get(key).unwrap().clone());
                            }
                        }
                    }
                    b"put" => node.item = Some(args.clone()),
                    other => panic!("{other:?}"),
                }
            }
            let answer = Value::from(dict([
                ("r", reply.into()),
                ("t", query.bytes("t").unwrap().into()),
                ("y", "r".into()),
            ]));
            socket.send_to(&answer.encode(), from).await.unwrap();
        }
    });
    (address, state)
}

#[tokio::test]
async fn packages_spread_between_installations_found_through_the_dht() {
    let (dht, _) = node();
    let data = package(PIECE * 3 + 12345);
    let length = data.len() as u64;
    let info = Arc::new(Info::build("fw-1.rshapp", length, &Memory(data.clone())).unwrap());
    let seed = client(vec![dht], 64 << 20);
    seed.seed(info.clone(), Arc::new(Memory(data.clone())));

    let output = tempfile::tempfile().unwrap();
    let done = Arc::new(AtomicU64::new(0));
    let first = client(vec![dht], 64 << 20);
    let file: Arc<File> = Arc::new(output);
    // The search is repeated, so it does not matter which side announces first.
    tokio::time::sleep(Duration::from_millis(200)).await;
    timeout(
        Duration::from_secs(10),
        first.download(info.hash(), length, file.clone(), &[], done.clone()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(done.load(Ordering::Relaxed), length);
    let mut copy = vec![0; data.len()];
    Storage::read_at(&*file, &mut copy, 0).unwrap();
    assert!(copy == data);
    assert_eq!(seed.stats().1, length);

    // The first downloader can now supply the next one on its own.
    drop(seed);
    first.seed(info.clone(), file);
    let second = client(vec![], 1 << 20);
    let hint = SocketAddrV4::new(LOCAL, first.port());
    let file = Arc::new(tempfile::tempfile().unwrap());
    timeout(
        Duration::from_secs(10),
        second.download(info.hash(), length, file.clone(), &[hint], Arc::default()),
    )
    .await
    .unwrap()
    .unwrap();
    Storage::read_at(&*file, &mut copy, 0).unwrap();
    assert!(copy == data);
    // A finished connection is closed again on both sides.
    for _ in 0..100 {
        if first.stats().0 == 0 && second.stats().0 == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("connections were left open");
}

#[tokio::test]
async fn corrupt_and_mismatched_packages_are_refused() {
    let data = package(PIECE + 5);
    let length = data.len() as u64;
    let info = Arc::new(Info::build("fw-1.rshapp", length, &Memory(data.clone())).unwrap());
    let mut wrong = data.clone();
    wrong[PIECE + 1] ^= 1;
    let bad = client(vec![], 64 << 20);
    bad.seed(info.clone(), Arc::new(Memory(wrong)));
    let hint = |c: &Client| SocketAddrV4::new(LOCAL, c.port());
    let user = client(vec![], 1 << 20);
    let good = client(vec![], 64 << 20);
    let hints = [hint(&bad), hint(&good)];
    let file = Arc::new(tempfile::tempfile().unwrap());
    let attempt = user.download(
        info.hash(),
        length,
        file.clone(),
        &hints[..1],
        Arc::default(),
    );
    assert!(timeout(Duration::from_secs(1), attempt).await.is_err());
    // A cancelled download can be started again, now with an honest peer.
    good.seed(info.clone(), Arc::new(Memory(data)));
    let attempt = user.download(info.hash(), length, file.clone(), &hints, Arc::default());
    assert_eq!(
        timeout(Duration::from_secs(10), attempt).await.unwrap(),
        Ok(())
    );
    // The announced length is checked against the torrent itself.
    let other = client(vec![], 1 << 20);
    let attempt = other.download(info.hash(), length - 1, file, &hints[1..], Arc::default());
    assert_eq!(
        timeout(Duration::from_secs(5), attempt).await.unwrap(),
        Err(Error::Invalid)
    );
}

#[tokio::test]
async fn the_newest_signed_feed_wins_and_is_stored_again() {
    let (dht, state) = node();
    let channel = "rustsimhub/stable";
    let old = signed(1, channel, 5, dict([("t", "old".into())]).into());
    let new = signed(1, channel, 6, dict([("t", "new".into())]).into());
    let publisher = client(vec![dht], 1);
    let found = publisher.feed(&new.key, channel, Some(new.clone())).await;
    assert_eq!(found, Ok(Some(new.clone())));
    let reader = client(vec![dht], 1);
    assert_eq!(
        reader.feed(&new.key, channel, None).await,
        Ok(Some(new.clone()))
    );
    assert_eq!(
        reader.feed(&new.key, channel, Some(old.clone())).await,
        Ok(Some(new.clone()))
    );
    // Another key, another channel or a changed value is ignored.
    let foreign = signed(2, channel, 9, dict([("t", "bad".into())]).into());
    assert_eq!(reader.feed(&foreign.key, channel, None).await, Ok(None));
    if let Some(Value::Dict(item)) = &mut state.lock().unwrap().item {
        item.insert(b"seq".to_vec(), 7.into());
    }
    assert_eq!(
        reader.feed(&new.key, channel, Some(old.clone())).await,
        Ok(Some(old))
    );
}

#[test]
fn feed_files_are_bound_to_key_channel_and_signature() {
    let item = signed(1, "rustsimhub/beta", 5, dict([("t", "x".into())]).into());
    let file = |item: &Item| {
        Value::from(dict([
            ("k", item.key.as_slice().into()),
            ("salt", item.channel.as_str().into()),
            ("seq", item.seq.into()),
            ("sig", item.signature.as_slice().into()),
            ("v", item.value.as_slice().into()),
        ]))
        .encode()
    };
    assert_eq!(
        Item::parse(&file(&item), &item.key, "rustsimhub/beta"),
        Some(item.clone())
    );
    assert_eq!(
        Item::parse(&file(&item), &item.key, "rustsimhub/stable"),
        None
    );
    assert_eq!(Item::parse(&file(&item), &[9; 32], "rustsimhub/beta"), None);
    let mut later = item.clone();
    later.seq += 1;
    assert_eq!(
        Item::parse(&file(&later), &item.key, "rustsimhub/beta"),
        None
    );
}

#[test]
fn peers_cannot_aim_the_device_at_private_or_reserved_addresses() {
    let mut link = link();
    link.local = false;
    for bad in [
        "10.0.0.1:6881",
        "192.168.1.1:6881",
        "127.0.0.1:6881",
        "169.254.1.1:6881",
        "100.64.0.1:6881",
        "198.18.0.1:6881",
        "0.1.2.3:6881",
        "224.0.0.1:6881",
        "255.255.255.255:6881",
        "8.8.8.8:80",
        "8.8.8.8:0",
    ] {
        assert!(!link.usable(&bad.parse().unwrap()), "{bad}");
    }
    assert!(link.usable(&"8.8.8.8:6881".parse().unwrap()));
}
