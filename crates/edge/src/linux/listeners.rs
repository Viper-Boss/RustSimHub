// SPDX-License-Identifier: AGPL-3.0-only
//! HTTPS listeners and their exact, short-lived Wi-Fi origins.
use super::{addresses, Arc, Result, SocketAddr, TcpListener};
use std::{future::poll_fn, net::IpAddr, sync::Weak, task::Poll};
use tokio::net::TcpStream;

type Origin = (Box<str>, Box<str>);
pub(super) type WifiOrigin = Weak<Origin>;

pub(super) fn daily(authority: &str) -> bool {
    authority
        .rsplit_once(':')
        .is_some_and(|(h, _)| h.ends_with(".local"))
}

fn wifi_ip(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v) if v.is_private() && v != addresses::USB0 && v != addresses::SETUP_AP)
}

// Old deployments pinned a DHCP address as an additional origin. It must not be
// usable on another socket after changing networks. Preserve DNS and USB entries.
pub(super) fn fixed_origins(origins: &[Origin]) -> Arc<[Origin]> {
    origins
        .iter()
        .filter(|(_, host)| {
            !host
                .parse::<SocketAddr>()
                .map(|a| a.ip())
                .or_else(|_| host.parse::<IpAddr>())
                .is_ok_and(wifi_ip)
        })
        .cloned()
        .collect()
}

pub(super) fn wifi_origin(addr: SocketAddr) -> Origin {
    let host = if addr.port() == 443 {
        addr.ip().to_string()
    } else {
        addr.to_string()
    };
    (format!("https://{host}").into(), host.into())
}

pub(super) fn bind_interface(
    address: SocketAddr,
    interface: &[u8],
) -> std::io::Result<TcpListener> {
    let socket = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None)?;
    socket.bind_device(Some(interface))?;
    socket.set_reuse_address(true)?;
    socket.set_nonblocking(true)?;
    socket.bind(&address.into())?;
    socket.listen(16)?;
    TcpListener::from_std(socket.into())
}

struct Bound {
    address: SocketAddr,
    listener: TcpListener,
    wifi: Option<Arc<Origin>>,
}

#[derive(Default)]
pub(super) struct Listeners(Vec<Bound>);

impl Listeners {
    pub(super) async fn refresh(
        &mut self,
        configured: &[SocketAddr],
        port: u16,
        follow: bool,
        wlan: &[std::net::Ipv4Addr],
    ) -> Result<()> {
        let wanted = addresses::followed(configured, port, follow, wlan);
        let is_wifi = |addr: SocketAddr| {
            follow && wifi_ip(addr.ip()) && wlan.iter().any(|ip| addr.ip() == *ip)
        };
        // Drop obsolete sockets before binding replacements, even after many DHCP changes.
        self.0.retain(|bound| {
            wanted.contains(&bound.address) && bound.wifi.is_some() == is_wifi(bound.address)
        });
        for address in wanted {
            if self.0.iter().any(|bound| bound.address == address) {
                continue;
            }
            let fixed = configured.contains(&address);
            // Keep the daily Wi-Fi listener off other interfaces even if a modem
            // has an overlapping private subnet. USB and configured binds are unchanged.
            let result = if !fixed && is_wifi(address) {
                bind_interface(address, b"wlan0")
            } else {
                TcpListener::bind(address).await
            };
            let listener = match result {
                Ok(listener) => listener,
                Err(e) if !fixed || e.kind() == std::io::ErrorKind::AddrNotAvailable => continue,
                Err(_) => return Err("listener unavailable"),
            };
            // Only followed wlan0 addresses may add an origin. Never infer it from HTTP headers.
            let wifi = is_wifi(address).then(|| Arc::new(wifi_origin(address)));
            self.0.push(Bound {
                address,
                listener,
                wifi,
            });
        }
        Ok(())
    }

    pub(super) async fn accept(
        &mut self,
    ) -> std::io::Result<(TcpStream, SocketAddr, Option<WifiOrigin>)> {
        poll_fn(|cx| {
            for (i, bound) in self.0.iter().enumerate() {
                if let Poll::Ready(result) = bound.listener.poll_accept(cx) {
                    let wifi = bound.wifi.as_ref().map(Arc::downgrade);
                    self.0.rotate_left(i + 1);
                    return Poll::Ready(result.map(|(stream, peer)| (stream, peer, wifi)));
                }
            }
            Poll::Pending
        })
        .await
    }
}
