// SPDX-License-Identifier: AGPL-3.0-only
//! TLS transport for the existing single-owner NasSimHub controller.
//! USB Ethernet and Wi-Fi use the same pairing, call lease and PCM authority
//! as the local NAS Bluetooth sidecar.
use super::{
    airsim::{handle, handle_nas_pcm},
    App,
};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, UnixStream},
    sync::Semaphore,
    task::JoinSet,
    time::timeout,
};
use tokio_rustls::TlsAcceptor;

pub(super) const PORT: u16 = 7602;
const DISCOVERY: &[u8] = b"RUSTSIMHUB-NAS/1\n";

fn private(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v) if v.is_private())
}

async fn connection(app: App, acceptor: TlsAcceptor, stream: tokio::net::TcpStream, peer: IpAddr) {
    if !private(peer) {
        return;
    }
    let _ = stream.set_nodelay(true);
    let Ok(Ok(mut stream)) = timeout(Duration::from_secs(3), acceptor.accept(stream)).await else {
        return;
    };
    let Ok(Ok(selector)) = timeout(Duration::from_secs(3), stream.read_u8()).await else {
        return;
    };
    match selector {
        1 | 2 => handle(&app, stream, peer, selector == 1).await,
        3 => {
            // The bounded local relay keeps the original PCM framing, lease
            // checks and rate negotiation while TLS protects both legs on LAN.
            let Ok((side, mut relay)) = UnixStream::pair() else {
                return;
            };
            for fd in [&side, &relay] {
                let sock = socket2::SockRef::from(fd);
                if sock.set_send_buffer_size(4096).is_err()
                    || sock.set_recv_buffer_size(4096).is_err()
                {
                    return;
                }
            }
            tokio::select! {
                _ = handle_nas_pcm(&app, side, peer) => {},
                _ = tokio::io::copy_bidirectional_with_sizes(&mut stream, &mut relay, 640, 640) => {},
            }
        }
        4 => {
            // No device identifiers, keys, SIM state or pairing data are sent.
            let _ = timeout(Duration::from_secs(1), stream.write_all(DISCOVERY)).await;
            let _ = timeout(Duration::from_secs(1), stream.shutdown()).await;
        }
        _ => {}
    }
}

async fn listener(app: App, acceptor: TlsAcceptor, listener: TcpListener) {
    let mut clients = JoinSet::new();
    loop {
        let next = tokio::select! {
            item = listener.accept() => item,
            Some(_) = clients.join_next(), if !clients.is_empty() => continue,
        };
        let Ok((stream, peer)) = next else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        if !private(peer.ip()) || !app.rate.lock().is_ok_and(|mut r| r.take()) {
            continue;
        }
        let Ok(permit) = app.limit.clone().try_acquire_owned() else {
            continue;
        };
        let (app, acceptor) = (app.clone(), acceptor.clone());
        clients.spawn(async move {
            let _permit = permit;
            connection(app, acceptor, stream, peer.ip()).await;
        });
    }
}

pub(in crate::linux) async fn serve(
    app: App,
    acceptor: TlsAcceptor,
    local: impl Fn() -> Vec<IpAddr> + Send + 'static,
) {
    let app = App {
        nas_bluetooth: true,
        rate: Arc::new(Mutex::new(crate::linux::ApiRate::independent())),
        limit: Arc::new(Semaphore::new(12)),
        ..app
    };
    let mut tasks = JoinSet::new();
    let mut bound = HashMap::<SocketAddr, tokio::task::AbortHandle>::new();
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let wanted: Vec<_> = local()
            .into_iter()
            .filter(|ip| private(*ip))
            .map(|ip| SocketAddr::new(ip, PORT))
            .collect();
        bound.retain(|addr, task| {
            if !task.is_finished() && wanted.contains(addr) {
                true
            } else {
                task.abort();
                false
            }
        });
        while tasks.try_join_next().is_some() {}
        for addr in wanted {
            if bound.len() >= 8 || bound.contains_key(&addr) {
                continue;
            }
            if let Ok(socket) = TcpListener::bind(addr).await {
                bound.insert(
                    addr,
                    tasks.spawn(listener(app.clone(), acceptor.clone(), socket)),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restrict_to_private_ipv4() {
        for allowed in ["192.168.1.3", "10.55.0.2", "172.16.1.1"] {
            assert!(private(allowed.parse().unwrap()));
        }
        for denied in [
            "0.0.0.0",
            "127.0.0.1",
            "8.8.8.8",
            "169.254.1.1",
            "::1",
            "fd00::1",
        ] {
            assert!(!private(denied.parse().unwrap()));
        }
    }
}
