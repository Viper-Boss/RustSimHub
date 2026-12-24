// SPDX-License-Identifier: AGPL-3.0-only
//! A small BitTorrent v1 client for signed update packages: single-file
//! torrents, IPv4 and TCP only, peers from the DHT, no trackers. Every socket is
//! bound to one interface. Callers must verify a finished package themselves.
pub mod bencode;
mod dht;
mod peer;
mod swarm;
mod torrent;
pub use dht::Item;
pub use swarm::{Client, Options};
pub use torrent::{Info, Storage, MAX_LENGTH, PIECE};

use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4},
};
use tokio::net::{TcpListener, TcpSocket, TcpStream, UdpSocket};

pub type Hash = [u8; 20];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not the package that the release described.
    Invalid,
    Network,
    Storage,
    /// A peer broke the protocol or sent a corrupt piece.
    Peer,
    /// A connection that no longer helps either side.
    Useless,
}

pub(crate) fn sha1(bytes: &[u8]) -> Hash {
    // Required by BitTorrent v1. Authenticity comes from the release signature.
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, bytes);
    let mut hash = [0; 20];
    hash.copy_from_slice(digest.as_ref());
    hash
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| Error::Network)?;
    Ok(bytes)
}

/// The only network path this client may use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub source: Ipv4Addr,
    /// Binds every socket to this device. `None` is for tests on one host.
    pub interface: Option<String>,
    /// Accepts private peer addresses, for tests on one host.
    pub local: bool,
}

impl Link {
    fn bind(&self, socket: socket2::SockRef<'_>) -> io::Result<()> {
        match &self.interface {
            Some(name) => socket.bind_device(Some(name.as_bytes())),
            None => Ok(()),
        }
    }

    pub(crate) fn udp(&self) -> io::Result<UdpSocket> {
        let socket = std::net::UdpSocket::bind(SocketAddrV4::new(self.source, 0))?;
        self.bind(socket2::SockRef::from(&socket))?;
        socket.set_nonblocking(true)?;
        UdpSocket::from_std(socket)
    }

    pub(crate) async fn connect(&self, to: SocketAddrV4) -> io::Result<TcpStream> {
        let socket = TcpSocket::new_v4()?;
        self.bind(socket2::SockRef::from(&socket))?;
        socket.bind(SocketAddrV4::new(self.source, 0).into())?;
        socket.connect(to.into()).await
    }

    pub(crate) fn listen(&self, port: u16) -> io::Result<TcpListener> {
        let socket = TcpSocket::new_v4()?;
        self.bind(socket2::SockRef::from(&socket))?;
        socket.set_reuseaddr(true)?;
        socket.bind(SocketAddrV4::new(self.source, port).into())?;
        socket.listen(8)
    }

    /// Rejects destinations a stranger could use to aim this device at its own
    /// network or at well-known services.
    pub(crate) fn usable(&self, to: &SocketAddrV4) -> bool {
        let ip = to.ip();
        let first = ip.octets()[0];
        if to.port() == 0 || ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() {
            return false;
        }
        self.local
            || (to.port() >= 1024
                && !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && first != 0
                && first < 224
                && !(first == 100 && ip.octets()[1] & 0xc0 == 64)
                && !(first == 198 && ip.octets()[1] & 0xfe == 18))
    }
}

#[cfg(test)]
mod tests;
