// SPDX-License-Identifier: AGPL-3.0-only
use rustsimhub_auth::{Auth, Error};
use serde_json::Value;
use std::{
    io::{Read, Write},
    os::{
        fd::AsFd,
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixStream},
    },
    sync::Mutex,
    time::Duration,
};

pub(crate) fn status(auth: &Mutex<Auth>, token: &str) -> rustsimhub_auth::Result<Value> {
    let owner = auth
        .try_lock()
        .map_err(|_| Error::Busy)?
        .owner_session(token)?;
    let state = request(b"S\n")?;
    if auth
        .try_lock()
        .map_err(|_| Error::Busy)?
        .owner_session(token)?
        != owner
    {
        return Err(Error::Forbidden);
    }
    Ok(state)
}

pub(crate) fn set(
    auth: &Mutex<Auth>,
    token: &str,
    expected: &str,
    mode: &str,
) -> rustsimhub_auth::Result<Value> {
    let owner = auth
        .try_lock()
        .map_err(|_| Error::Busy)?
        .recent_owner(token)?;
    let body = format!("C {expected} {mode}\n");
    let mut stream = connect(b"rustsimhub-bluetooth-mode-v1", Duration::from_secs(4))?;
    {
        let mut guard = auth.try_lock().map_err(|_| Error::Busy)?;
        if guard.recent_owner(token)? != owner {
            return Err(Error::Forbidden);
        }
        stream.write_all(body.as_bytes()).map_err(|_| Error::Busy)?;
    }
    read_reply(stream)
}

pub(crate) fn request(input: &[u8]) -> rustsimhub_auth::Result<Value> {
    request_on(
        b"rustsimhub-bluetooth-mode-v1",
        input,
        Duration::from_secs(4),
    )
}

pub(crate) fn request_on(
    socket: &[u8],
    input: &[u8],
    timeout: Duration,
) -> rustsimhub_auth::Result<Value> {
    let mut stream = connect(socket, timeout)?;
    stream.write_all(input).map_err(|_| Error::Busy)?;
    read_reply(stream)
}

pub(crate) fn connect(socket: &[u8], timeout: Duration) -> rustsimhub_auth::Result<UnixStream> {
    let unavailable = |_| Error::Busy;
    let address = SocketAddr::from_abstract_name(socket).map_err(unavailable)?;
    let stream = UnixStream::connect_addr(&address).map_err(unavailable)?;
    let credentials =
        rustix::net::sockopt::socket_peercred(stream.as_fd()).map_err(|_| Error::Busy)?;
    if !credentials.uid.is_root() {
        return Err(Error::Forbidden);
    }
    stream
        .set_read_timeout(Some(timeout))
        .map_err(unavailable)?;
    stream
        .set_write_timeout(Some(Duration::from_secs(1)))
        .map_err(unavailable)?;
    Ok(stream)
}

pub(crate) fn read_reply(stream: UnixStream) -> rustsimhub_auth::Result<Value> {
    let mut reply = Vec::with_capacity(192);
    stream
        .take(512)
        .read_to_end(&mut reply)
        .map_err(|_| Error::Busy)?;
    serde_json::from_slice(&reply).map_err(|_| Error::Busy)
}
