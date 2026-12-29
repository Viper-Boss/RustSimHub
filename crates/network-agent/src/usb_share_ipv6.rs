// SPDX-License-Identifier: AGPL-3.0-only
use super::{firewall, live_link, Dns, Setting};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, ErrorKind},
    net::Ipv6Addr,
    process::{Child, Command},
};

const SNAPSHOT: &str = "/run/rustsimhub-usb-share/ipv6";
const FORWARDING: &str = "/proc/sys/net/ipv6/conf/all/forwarding";
const WLAN_RA: &str = "/proc/sys/net/ipv6/conf/wlan0/accept_ra";
const USB_DISABLED: &str = "/proc/sys/net/ipv6/conf/usb0/disable_ipv6";
const USB_ADDRESS_MODE: &str = "/proc/sys/net/ipv6/conf/usb0/addr_gen_mode";

#[derive(Clone, Copy)]
pub(super) enum Rules {
    Off,
    Guard,
    Share(Ipv6Addr),
}

impl Rules {
    pub(super) fn nft(self) -> (String, String) {
        let drop = "meta nfproto ipv6 drop";
        match self {
            Self::Off => (String::new(), String::new()),
            Self::Guard => (drop.into(), String::new()),
            Self::Share(prefix) => (
                format!(
                    "iifname \"usb0\" oifname \"wlan0\" ip6 saddr {prefix}/64 ip6 daddr 2000::/3 ct state {{ new, established, related }} accept\n\
                     iifname \"wlan0\" oifname \"usb0\" ip6 daddr {prefix}/64 ct state {{ established, related }} accept\n{drop}"
                ),
                format!(
                    "iifname \"usb0\" oifname \"wlan0\" ip6 saddr {prefix}/64 ip6 daddr 2000::/3 masquerade"
                ),
            ),
        }
    }
}

fn prefix(machine_id: &str) -> io::Result<Ipv6Addr> {
    let id = machine_id.trim();
    if id.len() != 32 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(ErrorKind::InvalidData.into());
    }
    let digest = Sha256::new()
        .chain_update(b"RustSimHub USB IPv6 ULA v1\0")
        .chain_update(id.as_bytes())
        .finalize();
    Ok(Ipv6Addr::from([
        0xfd, digest[0], digest[1], digest[2], digest[3], digest[4], 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ]))
}

fn public_wifi_address(addrs: &str) -> bool {
    addrs.lines().any(|row| {
        let fields: Vec<_> = row.split_whitespace().collect();
        matches!(fields.as_slice(), [addr, _, _, "00", flags, "wlan0"]
            if addr.starts_with(['2', '3']) && u32::from_str_radix(flags, 16).is_ok_and(|f| f & 0x68 == 0))
    })
}

fn wifi_default(routes: &str) -> bool {
    routes.lines().any(|row| {
        let fields: Vec<_> = row.split_whitespace().collect();
        matches!(fields.as_slice(), ["00000000000000000000000000000000", "00", _, "00", _, _, _, _, flags, "wlan0"]
            if u32::from_str_radix(flags, 16).is_ok_and(|f| f & 0x201 == 1))
    })
}

fn upstream() -> bool {
    live_link("usb0")
        && live_link("wlan0")
        && fs::read_to_string("/proc/net/if_inet6").is_ok_and(|value| public_wifi_address(&value))
        && fs::read_to_string("/proc/net/ipv6_route").is_ok_and(|value| wifi_default(&value))
}

fn usb_addr(prefix: Ipv6Addr) -> Ipv6Addr {
    Ipv6Addr::from(u128::from(prefix) | 2)
}

fn link_local(prefix: Ipv6Addr) -> Ipv6Addr {
    let [_, a, b, c, ..] = prefix.segments();
    Ipv6Addr::new(0xfe80, 0, 0, 0, 0, a, b, c | 2)
}

fn usb_has_addr(address: Ipv6Addr) -> io::Result<bool> {
    let addr = format!("{:032x}", u128::from(address));
    Ok(fs::read_to_string("/proc/net/if_inet6")?
        .lines()
        .any(|row| {
            let mut fields = row.split_whitespace();
            fields.next() == Some(addr.as_str()) && fields.last() == Some("usb0")
        }))
}

fn usb_has_link_local() -> bool {
    fs::read_to_string("/proc/net/if_inet6").is_ok_and(|addrs| {
        addrs.lines().any(|row| {
            let fields: Vec<_> = row.split_whitespace().collect();
            matches!(fields.as_slice(), [_, _, _, "20", flags, "usb0"]
                if u32::from_str_radix(flags, 16).is_ok_and(|f| f & 0x48 == 0))
        })
    })
}

fn ip_addr(operation: &str, address: Ipv6Addr) -> io::Result<()> {
    let status = Command::new("/usr/bin/timeout")
        .args(["-k", "1", "2", "/usr/sbin/ip", "-6", "addr", operation])
        .arg(format!("{address}/64"))
        .args(["dev", "usb0"])
        .status()?;
    if !status.success() {
        return Err(io::Error::other("USB IPv6 address change failed"));
    }
    Ok(())
}

struct Snapshot {
    prefix: Ipv6Addr,
    wlan_ra: u8,
    usb_disabled: u8,
    add_link_local: bool,
}

fn knob(path: &str, max: u8) -> io::Result<u8> {
    fs::read_to_string(path)?
        .trim()
        .parse::<u8>()
        .ok()
        .filter(|value| *value <= max)
        .ok_or_else(|| ErrorKind::InvalidData.into())
}

impl Snapshot {
    fn capture() -> io::Result<Self> {
        // The current kernel routes IPv6 through a global switch. Leave any
        // existing IPv6 router policy in control of the machine.
        for entry in fs::read_dir("/proc/sys/net/ipv6/conf")? {
            if knob(&entry?.path().join("forwarding").to_string_lossy(), 1)? != 0 {
                return Err(io::Error::other("another IPv6 forwarding policy is active"));
            }
        }
        let prefix = prefix(&fs::read_to_string("/etc/machine-id")?)?;
        if usb_has_addr(usb_addr(prefix))? {
            return Err(io::Error::other("USB sharing IPv6 gateway already exists"));
        }
        Ok(Self {
            prefix,
            wlan_ra: knob(WLAN_RA, 2)?,
            usb_disabled: knob(USB_DISABLED, 1)?,
            add_link_local: knob(USB_ADDRESS_MODE, 3)? == 1 && !usb_has_link_local(),
        })
    }

    fn save(&self) -> io::Result<()> {
        let next = format!("{SNAPSHOT}.next");
        fs::write(
            &next,
            format!(
                "{} {} {} {}\n",
                self.prefix,
                self.wlan_ra,
                self.usb_disabled,
                u8::from(self.add_link_local)
            ),
        )?;
        fs::rename(&next, SNAPSHOT)
    }

    fn load() -> io::Result<Option<Self>> {
        let value = match fs::read_to_string(SNAPSHOT) {
            Ok(value) => value,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let fields: Vec<_> = value.split_whitespace().collect();
        let [prefix, wlan_ra, usb_disabled, add_link_local] = fields.as_slice() else {
            return Err(ErrorKind::InvalidData.into());
        };
        let prefix: Ipv6Addr = prefix.parse().map_err(|_| ErrorKind::InvalidData)?;
        if prefix.octets()[0] != 0xfd || u128::from(prefix) as u64 != 0 {
            return Err(ErrorKind::InvalidData.into());
        }
        let wlan_ra = wlan_ra
            .parse::<u8>()
            .ok()
            .filter(|n| *n <= 2)
            .ok_or(ErrorKind::InvalidData)?;
        let usb_disabled = usb_disabled
            .parse::<u8>()
            .ok()
            .filter(|n| *n <= 1)
            .ok_or(ErrorKind::InvalidData)?;
        Ok(Some(Self {
            prefix,
            wlan_ra,
            usb_disabled,
            add_link_local: match *add_link_local {
                "0" => false,
                "1" => true,
                _ => return Err(ErrorKind::InvalidData.into()),
            },
        }))
    }

    fn restore(self) -> io::Result<()> {
        fs::write(FORWARDING, "0\n")?;
        if self.wlan_ra == 1 && live_interface(WLAN_RA)? {
            fs::write(WLAN_RA, "1\n")?;
        }
        for address in [
            Some(usb_addr(self.prefix)),
            self.add_link_local.then(|| link_local(self.prefix)),
        ]
        .into_iter()
        .flatten()
        {
            if usb_has_addr(address)? {
                ip_addr("del", address)?;
            }
        }
        if live_interface(USB_DISABLED)? {
            fs::write(USB_DISABLED, format!("{}\n", self.usb_disabled))?;
        }
        fs::remove_file(SNAPSHOT)
    }
}

fn live_interface(path: &str) -> io::Result<bool> {
    std::path::Path::new(path).try_exists()
}

pub(super) fn dns_option(dns: Dns) -> String {
    match dns {
        Dns::Cloudflare => {
            "--dhcp-option=option6:dns-server,[2606:4700:4700::1111],[2606:4700:4700::1001]".into()
        }
        Dns::Quad9 => "--dhcp-option=option6:dns-server,[2620:fe::fe],[2620:fe::9]".into(),
        Dns::Custom(resolvers) => {
            // No IPv6 resolver means suppress the default advertisement.
            // Continue announcing the route and prefix for dual-stack clients.
            let mut arg = String::from("--dhcp-option=option6:dns-server");
            for ip in resolvers.ipv6() {
                arg.push_str(&format!(",[{ip}]"));
            }
            arg
        }
    }
}

fn router_advertisements(prefix: Ipv6Addr, dns: Dns) -> io::Result<Child> {
    advertisement_command(prefix, dns).spawn()
}

pub(super) fn advertisement_command(prefix: Ipv6Addr, dns: Dns) -> Command {
    let mut command = Command::new("/usr/sbin/dnsmasq");
    command
        .args([
            "--keep-in-foreground",
            "--conf-file=/dev/null",
            "--port=0",
            "--no-resolv",
            "--no-hosts",
            "--interface=usb0",
            "--bind-dynamic",
            "--leasefile-ro",
            "--pid-file=",
            "--log-facility=-",
            "--enable-ra",
            "--ra-param=usb0,10,30",
            "--user=nobody",
            "--group=nogroup",
        ])
        .arg(dns_option(dns))
        .arg(format!("--dhcp-range={prefix},ra-only,64,2m"));
    command
}

#[derive(Default)]
pub(super) struct Runtime {
    ra: Option<(Child, Ipv6Addr)>,
}

impl Runtime {
    pub(super) fn ready(&self) -> bool {
        self.ra.is_some() && upstream() && usb_has_link_local()
    }

    pub(super) fn stop(&mut self, ipv4: bool) -> io::Result<()> {
        if let Some((mut child, _)) = self.ra.take() {
            let _ = child.kill();
            child.wait()?;
        }
        if live_interface(SNAPSHOT)? {
            firewall(ipv4, Rules::Guard)?;
            if let Some(snapshot) = Snapshot::load()? {
                snapshot.restore()?;
            }
            firewall(ipv4, Rules::Off)?;
        } else if !ipv4 {
            firewall(false, Rules::Off)?;
        }
        Ok(())
    }

    fn start(&mut self, dns: Dns) -> io::Result<()> {
        let snapshot = Snapshot::capture()?;
        firewall(true, Rules::Guard)?;
        let result = (|| {
            snapshot.save()?;
            fs::write(USB_DISABLED, "0\n")?;
            // The USB management profile may suppress autogenerated IPv6
            // addresses. Router Advertisements require a link-local source.
            if snapshot.add_link_local {
                ip_addr("add", link_local(snapshot.prefix))?;
            }
            ip_addr("add", usb_addr(snapshot.prefix))?;
            if snapshot.wlan_ra == 1 {
                fs::write(WLAN_RA, "2\n")?;
            }
            fs::write(FORWARDING, "1\n")?;
            firewall(true, Rules::Share(snapshot.prefix))?;
            self.ra = Some((
                router_advertisements(snapshot.prefix, dns)?,
                snapshot.prefix,
            ));
            Ok(())
        })();
        if result.is_err() {
            self.stop(true)?;
            firewall(true, Rules::Off)?;
        }
        result
    }

    pub(super) fn reconcile(&mut self, setting: Setting) -> io::Result<()> {
        let wanted = setting.enabled && upstream();
        if let Some((child, prefix)) = &mut self.ra {
            if wanted
                && child.try_wait()?.is_none()
                && usb_has_addr(usb_addr(*prefix))?
                && knob(FORWARDING, 1)? == 1
            {
                return Ok(());
            }
            self.stop(setting.enabled)?;
            return Ok(());
        }
        if live_interface(SNAPSHOT)? {
            self.stop(setting.enabled)?;
        }
        if wanted {
            self.start(setting.dns)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ula_stable_and_distinct() {
        let a = "0123456789abcdef0123456789abcdef";
        let b = "1123456789abcdef0123456789abcdef";
        let address = prefix(a).unwrap();
        assert_eq!(address, prefix(&format!("{a}\n")).unwrap());
        assert_eq!(address.octets()[0], 0xfd);
        assert_eq!(address.segments()[4..], [0; 4]);
        assert_ne!(address, prefix(b).unwrap());
        assert!(prefix("uninitialized").is_err());
    }

    #[test]
    fn upstream_requires_public_wifi_address_and_usable_wifi_route() {
        let addr = "20010000000000000000000000000002 02 40 00 80 wlan0";
        assert!(public_wifi_address(addr));
        for bad in [
            addr.replace("2001", "fd00"),
            addr.replace("80", "a0"),
            addr.replace("wlan0", "wwan0"),
        ] {
            assert!(!public_wifi_address(&bad));
        }
        let route = "00000000000000000000000000000000 00 00000000000000000000000000000000 00 fe800000000000000000000000000001 00000200 00000000 00000000 00050003 wlan0";
        assert!(wifi_default(route));
        assert!(!wifi_default(&route.replace("00050003", "00200201")));
        assert!(!wifi_default(&route.replace("wlan0", "wwan0")));
    }

    #[test]
    fn only_usb_outbound_wifi_and_related_return_are_allowed() {
        let (forward, nat) = Rules::Share("fd00:1234:5678::".parse().unwrap()).nft();
        let lines: Vec<_> = forward.lines().collect();
        assert!(lines[0].contains(
            "iifname \"usb0\" oifname \"wlan0\" ip6 saddr fd00:1234:5678::/64 ip6 daddr 2000::/3"
        ));
        assert!(lines[1].contains("iifname \"wlan0\" oifname \"usb0\" ip6 daddr fd00:1234:5678::/64 ct state { established, related }"));
        assert_eq!(lines[2], "meta nfproto ipv6 drop");
        assert!(nat.ends_with("ip6 daddr 2000::/3 masquerade"));
        assert!(Rules::Guard.nft().1.is_empty());
        assert!(Rules::Off.nft().0.is_empty());
    }
}
