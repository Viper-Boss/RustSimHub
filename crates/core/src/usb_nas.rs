// SPDX-License-Identifier: AGPL-3.0-only
use rustsimhub_auth::{usb_nas::Request, Auth, Error};
use rustsimhub_wire::AuthCommand;
use serde_json::{json, Value};
use std::{
    fs,
    io::{self, Read, Write},
    net::Shutdown,
    os::{
        fd::AsFd,
        linux::net::SocketAddrExt,
        unix::{
            fs::{FileTypeExt, MetadataExt},
            net::{SocketAddr, UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

const SOCKET: &[u8] = b"rustsimhub-usb-nas-v1";
const CORE_UID: u32 = 986;
const LIMIT: u64 = 1024;
const REPLY_LIMIT: u64 = 4096;
const DEADLINE: Duration = Duration::from_secs(3);

pub(crate) fn voice_settings(
    auth: &Mutex<Auth>,
    directory: &Path,
    command: AuthCommand,
) -> Result<Value, Error> {
    let mut auth = auth.try_lock().map_err(|_| Error::Busy)?;
    let preference = match command {
        AuthCommand::UsbVoiceStatus { token } => auth.usb_voice_preference(directory, &token)?,
        AuthCommand::SetUsbVoicePreference {
            token,
            generation,
            expected,
            preferred,
        } => auth.set_usb_voice_preference(directory, &token, generation, expected, preferred)?,
        _ => return Err(Error::InvalidInput),
    };
    Ok(json!({
        "generation": preference.generation,
        "preferred": preference.preferred,
        "effective": "independent",
    }))
}

fn dispatch(auth: &Mutex<Auth>, directory: PathBuf, body: &[u8]) -> Value {
    let result = (|| {
        let request: Request = serde_json::from_slice(body).map_err(|_| Error::InvalidInput)?;
        auth.try_lock().map_err(|_| Error::Busy)?.usb_nas(
            &directory,
            request,
            super::usb_nas_telemetry::snapshot,
        )
    })();
    match result {
        Ok(reply) => json!({"ok": true, "reply": reply}),
        Err(error) => json!({"ok": false, "error": match error {
            Error::RecordsChanged => "binding_changed",
            Error::Forbidden => "proof_rejected",
            Error::InvalidInput => "invalid_request",
            Error::Busy => "busy",
            _ => "unavailable",
        }}),
    }
}

pub(crate) async fn serve(auth: Arc<Mutex<Auth>>, directory: PathBuf) -> io::Result<()> {
    let listener = UnixListener::bind_addr(&SocketAddr::from_abstract_name(SOCKET)?)?;
    listener.set_nonblocking(true)?;
    let listener = tokio::net::UnixListener::from_std(listener)?;
    loop {
        let (mut peer, _) = listener.accept().await?;
        if !peer.peer_cred().is_ok_and(|cred| cred.uid() == 0) {
            continue;
        }
        let mut body = Vec::new();
        let read = timeout(DEADLINE, (&mut peer).take(LIMIT + 1).read_to_end(&mut body)).await;
        if !matches!(read, Ok(Ok(count)) if count as u64 <= LIMIT) {
            continue;
        }
        let auth = auth.clone();
        let directory = directory.clone();
        let reply = tokio::task::spawn_blocking(move || dispatch(&auth, directory, &body)).await;
        if let Ok(reply) = reply {
            let _ = timeout(DEADLINE, peer.write_all(reply.to_string().as_bytes())).await;
        }
    }
}

/// Only the maintenance wrapper writing to the gadget's physical tty invokes
/// this finite relay. Its stdin is a pipe containing the already bounded line.
pub(crate) fn relay() -> io::Result<()> {
    let tty = fs::metadata("/dev/ttyGS0")?;
    let output = fs::metadata("/proc/self/fd/1")?;
    if !rustix::process::geteuid().is_root()
        || !tty.file_type().is_char_device()
        || !output.file_type().is_char_device()
        || tty.rdev() != output.rdev()
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut body = Vec::new();
    io::stdin().take(LIMIT + 1).read_to_end(&mut body)?;
    if body.len() as u64 > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut stream = UnixStream::connect_addr(&SocketAddr::from_abstract_name(SOCKET)?)?;
    if rustix::net::sockopt::socket_peercred(stream.as_fd())?
        .uid
        .as_raw()
        != CORE_UID
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    stream.set_read_timeout(Some(DEADLINE))?;
    stream.set_write_timeout(Some(DEADLINE))?;
    stream.write_all(&body)?;
    stream.shutdown(Shutdown::Write)?;
    let mut reply = Vec::new();
    stream.take(REPLY_LIMIT + 1).read_to_end(&mut reply)?;
    if reply.is_empty() || reply.len() as u64 > REPLY_LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut stdout = io::stdout().lock();
    stdout.write_all(&reply)?;
    stdout.write_all(b"\n")
}
