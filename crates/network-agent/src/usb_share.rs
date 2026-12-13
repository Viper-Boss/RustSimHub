// SPDX-License-Identifier: AGPL-3.0-only
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    os::{
        fd::AsFd,
        linux::net::SocketAddrExt,
        unix::{
            fs::{MetadataExt, OpenOptionsExt},
            net::{SocketAddr, UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[path = "usb_share_ipv6.rs"]
mod ipv6;
use ipv6::{Rules as V6Rules, Runtime as V6Runtime};

const STORE: &str = "/var/lib/rustsimhub/rustsimhub-v1/system";
const FILE: &str = "usb-share";
const APPLY_UNCONFIRMED: &str = "/run/rustsimhub-usb-share/apply-unconfirmed";
const DHCP: &str = "rustsimhub-usb-dhcp.service";
const FORWARDING: [&str; 2] = [
    "/proc/sys/net/ipv4/conf/usb0/forwarding",
    "/proc/sys/net/ipv4/conf/wlan0/forwarding",
];
const TABLE: &str = "rustsimhub_usb_share";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dns {
    Cloudflare,
    Quad9,
}

impl Dns {
    fn name(self) -> &'static str {
        match self {
            Self::Cloudflare => "cloudflare",
            Self::Quad9 => "quad9",
        }
    }

    fn dhcp_option(self) -> &'static str {
        match self {
            Self::Cloudflare => "--dhcp-option=option:dns-server,1.1.1.1,1.0.0.1",
            Self::Quad9 => "--dhcp-option=option:dns-server,9.9.9.9,149.112.112.112",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Setting {
    enabled: bool,
    dns: Dns,
}

const DEFAULT: Setting = Setting {
    enabled: false,
    dns: Dns::Cloudflare,
};

fn parse(value: &str) -> Option<Setting> {
    let (enabled, dns) = value.trim_end_matches('\n').split_once(' ')?;
    Some(Setting {
        enabled: match enabled {
            "0" => false,
            "1" => true,
            _ => return None,
        },
        dns: match dns {
            "cloudflare" => Dns::Cloudflare,
            "quad9" => Dns::Quad9,
            _ => return None,
        },
    })
}

fn load(store: &Path) -> io::Result<Setting> {
    let result = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(store.join(FILE));
    let file = match result {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(DEFAULT),
        Err(error) => return Err(error),
    };
    let info = file.metadata()?;
    if !info.is_file() || info.uid() != 0 || info.mode() & 0o777 != 0o600 || info.nlink() != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let mut value = String::new();
    file.take(64).read_to_string(&mut value)?;
    parse(&value).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

fn save(store: &Path, next: Setting) -> io::Result<()> {
    let path = store.join(".usb-share.next");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    let result = (|| {
        writeln!(file, "{} {}", u8::from(next.enabled), next.dns.name())?;
        file.sync_all()?;
        fs::rename(&path, store.join(FILE))?;
        // The rename is the commit point, including when a subsequent sync
        // reports a storage fault. The caller can reload the current value.
        File::open(store)?.sync_all()
    })();
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

fn rules(enabled: bool, v6: V6Rules) -> String {
    let (forward, nat) = if enabled {
        (
            "iifname \"usb0\" oifname \"wlan0\" ip saddr 10.55.0.1 ct state { new, established, related } accept\n\
             iifname \"wlan0\" oifname \"usb0\" ip daddr 10.55.0.1 ct state { established, related } accept",
            "iifname \"usb0\" oifname \"wlan0\" ip saddr 10.55.0.1 masquerade",
        )
    } else {
        ("", "")
    };
    let (v6_forward, v6_nat) = v6.nft();
    format!(
        "destroy table inet {TABLE}\n\
         table inet {TABLE} {{\n\
         chain forward {{ type filter hook forward priority -5; policy accept;\n\
         {forward}\n\
         {v6_forward}\n\
         iifname \"usb0\" drop\n\
         oifname \"usb0\" drop\n\
         }}\n\
         chain postrouting {{ type nat hook postrouting priority srcnat; policy accept;\n\
         {nat}\n\
         {v6_nat}\n\
         }}\n\
         }}\n"
    )
}

fn firewall(enabled: bool, v6: V6Rules) -> io::Result<()> {
    let mut child = Command::new("/usr/bin/timeout")
        .args(["-k", "1", "3", "/usr/sbin/nft", "-f", "-"])
        .stdin(Stdio::piped())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("missing nft input"))?
        .write_all(rules(enabled, v6).as_bytes());
    let status = child.wait()?;
    written?;
    if !status.success() {
        return Err(io::Error::other("USB forwarding rules rejected"));
    }
    Ok(())
}

fn restart_dhcp() -> io::Result<()> {
    let success = Command::new("/usr/bin/timeout")
        .args(["-k", "1", "5", "/usr/bin/systemctl", "restart", DHCP])
        .status()?
        .success();
    if !success {
        return Err(io::Error::other("USB DHCP did not restart"));
    }
    Ok(())
}

fn enable_forwarding() -> io::Result<()> {
    for path in FORWARDING {
        fs::write(path, "1\n")?;
    }
    Ok(())
}

fn live_link(interface: &str) -> bool {
    fs::read_to_string(format!("/sys/class/net/{interface}/carrier"))
        .is_ok_and(|value| value.trim() == "1")
}

fn wlan_default() -> bool {
    fs::read_to_string("/proc/net/route").is_ok_and(|routes| {
        routes.lines().any(|row| {
            let mut fields = row.split_whitespace();
            fields.next() == Some("wlan0") && fields.next() == Some("00000000")
        })
    })
}

fn state(setting: Setting, v6: &V6Runtime, unconfirmed: bool) -> Value {
    json!({
        "enabled": setting.enabled,
        "dns": setting.dns.name(),
        "apply_unconfirmed": unconfirmed,
        "wifi_ready": live_link("wlan0") && wlan_default(),
        "ipv6_ready": !unconfirmed && setting.enabled && v6.ready(),
        "usb_connected": live_link("usb0"),
        "gateway": "10.55.0.2",
    })
}

fn change(
    store: &Path,
    pending: &Path,
    old: Setting,
    next: Setting,
    v6: &mut V6Runtime,
) -> io::Result<()> {
    let was_unconfirmed = pending.try_exists()?;
    if old == next && !was_unconfirmed {
        return Ok(());
    }
    // Keep an incomplete change visible across a service restart. The
    // periodic IPv6 path must not reopen forwarding based on a saved file alone.
    if !was_unconfirmed {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(pending)?;
    }

    let apply = |setting: Setting, v6: &mut V6Runtime| {
        v6.stop(false)?;
        if setting.enabled {
            enable_forwarding()?;
        }
        save(store, setting)?;
        restart_dhcp()?;
        if setting.enabled {
            firewall(true, V6Rules::Off)?;
        }
        fs::remove_file(pending)
    };
    let result = apply(next, v6);
    if result.is_err() && (was_unconfirmed || apply(old, v6).is_err()) {
        // Leave the marker in place until an owner explicitly reapplies the
        // saved settings. Retry the deny rules even if IPv6 cleanup failed.
        let _ = v6.stop(false);
        let _ = firewall(false, V6Rules::Off);
        return Err(io::Error::other(
            "USB sharing settings could not be confirmed",
        ));
    }
    result
}

fn dhcp(setting: Setting) -> io::Error {
    let options = if setting.enabled {
        [
            "--dhcp-option=option:router,10.55.0.2",
            setting.dns.dhcp_option(),
        ]
    } else {
        [
            "--dhcp-option=option:router",
            "--dhcp-option=option:dns-server",
        ]
    };
    Command::new("/usr/sbin/dnsmasq")
        .args([
            "--keep-in-foreground",
            "--conf-file=/dev/null",
            "--port=0",
            "--no-resolv",
            "--no-hosts",
            "--interface=usb0",
            "--bind-dynamic",
            "--dhcp-authoritative",
            "--leasefile-ro",
            "--pid-file=",
            "--log-facility=-",
            "--dhcp-range=10.55.0.1,10.55.0.1,255.255.255.248,10m",
            "--dhcp-option=option:domain-name",
            "--user=nobody",
            "--group=nogroup",
        ])
        .args(options)
        .exec()
}

fn request(
    store: &Path,
    pending: &Path,
    mut stream: UnixStream,
    owner: u32,
    v6: &mut V6Runtime,
) -> io::Result<()> {
    if rustix::net::sockopt::socket_peercred(stream.as_fd())?
        .uid
        .as_raw()
        != owner
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut line = String::new();
    BufReader::new((&stream).take(32)).read_line(&mut line)?;
    let previous = load(store)?;
    let reply = match line.as_str() {
        "S\n" => state(previous, v6, pending.try_exists().unwrap_or(true)),
        mutation if mutation.ends_with('\n') => {
            let next = mutation
                .strip_prefix("C ")
                .and_then(parse)
                .ok_or(io::ErrorKind::InvalidData)?;
            match change(store, pending, previous, next, v6) {
                Ok(()) => state(next, v6, false),
                Err(error) => {
                    eprintln!("USB sharing configuration: {error}");
                    json!({"error": "apply_failed"})
                }
            }
        }
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    stream.write_all(reply.to_string().as_bytes())
}

pub fn run() -> io::Result<()> {
    let store = Path::new(STORE);
    match std::env::args().nth(1).as_deref() {
        Some("dhcp") => return Err(dhcp(load(store).unwrap_or(DEFAULT))),
        Some("guard") => return V6Runtime::default().stop(false),
        None => {}
        Some(_) => return Err(io::ErrorKind::InvalidInput.into()),
    }
    let mut v6 = V6Runtime::default();
    v6.stop(false)?;
    fs::remove_file(store.join(".usb-share.next")).or_else(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            Ok(())
        } else {
            Err(error)
        }
    })?;
    let pending = Path::new(APPLY_UNCONFIRMED);
    let configuration = load(store)?;
    if configuration.enabled && !pending.try_exists()? {
        enable_forwarding()?;
        firewall(true, V6Rules::Off)?;
    }
    let output = Command::new("/usr/bin/getent")
        .args(["passwd", "rustsimhub-core"])
        .output()?;
    let uid = std::str::from_utf8(&output.stdout)
        .ok()
        .and_then(|value| value.split(':').nth(2))
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|uid| *uid > 0 && output.status.success())
        .ok_or_else(|| io::Error::other("missing Core user"))?;
    let listener =
        UnixListener::bind_addr(&SocketAddr::from_abstract_name(b"rustsimhub-usb-share-v1")?)?;
    listener.set_nonblocking(true)?;
    let mut next_check = Instant::now();
    loop {
        if Instant::now() >= next_check {
            let unconfirmed = pending.try_exists().unwrap_or(true);
            let delay = match if unconfirmed {
                v6.stop(false)
            } else {
                v6.reconcile(load(store).unwrap_or(DEFAULT))
            } {
                Ok(()) if unconfirmed => 10,
                Ok(()) => 2,
                Err(error) => {
                    eprintln!("USB IPv6 sharing: {error}");
                    10
                }
            };
            next_check = Instant::now() + Duration::from_secs(delay);
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = request(store, pending, stream, uid, &mut v6);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_boolean_and_named_dns_can_be_saved() {
        assert_eq!(parse("0 cloudflare\n"), Some(DEFAULT));
        assert_eq!(
            parse("1 quad9").unwrap().dns.dhcp_option(),
            "--dhcp-option=option:dns-server,9.9.9.9,149.112.112.112"
        );
        for value in [
            "2 quad9",
            "1 quad9 extra",
            "1 wlan0",
            "0 192.168.1.2",
            "1 cloudflare\n0 quad9",
        ] {
            assert_eq!(parse(value), None);
        }
    }

    #[test]
    fn firewall_never_allows_an_alternate_uplink() {
        let off = rules(false, V6Rules::Off);
        assert!(off.contains("iifname \"usb0\" drop") && off.contains("oifname \"usb0\" drop"));
        assert!(!off.contains("masquerade"));
        let on = rules(true, V6Rules::Off);
        assert!(on.contains("iifname \"usb0\" oifname \"wlan0\" ip saddr 10.55.0.1"));
        assert!(on.contains("ip daddr 10.55.0.1 ct state { established, related }"));
        assert!(!on.contains("wwan"));
    }
}
