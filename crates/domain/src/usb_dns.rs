// SPDX-License-Identifier: AGPL-3.0-only
//! USB clients receive numeric resolver addresses. Neither the owner RPC nor
//! the local DHCP helper accepts an arbitrary command line, interface or URL.
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsbShareDns {
    Cloudflare,
    Quad9,
    Custom(Resolvers),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Fields")]
pub struct Resolvers {
    primary: Ipv4Addr,
    secondary: Option<Ipv4Addr>,
    primary6: Option<Ipv6Addr>,
    secondary6: Option<Ipv6Addr>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fields {
    primary: Ipv4Addr,
    secondary: Option<Ipv4Addr>,
    primary6: Option<Ipv6Addr>,
    secondary6: Option<Ipv6Addr>,
}

impl TryFrom<Fields> for Resolvers {
    type Error = &'static str;
    fn try_from(f: Fields) -> Result<Self, Self::Error> {
        let usable = |ip: Ipv4Addr| {
            !matches!(
                ip.octets(),
                [0 | 127 | 224..=255, ..] | [169, 254, ..] | [10, 55, 0, 0..=7]
            )
        };
        // Match the USB firewall. Private LAN IPv4 is useful for a router
        // or a local DNS server. Only 2000::/3 is routed upstream on IPv6.
        if !usable(f.primary)
            || f.secondary.is_some_and(|ip| !usable(ip) || ip == f.primary)
            || [f.primary6, f.secondary6]
                .into_iter()
                .flatten()
                .any(|ip| ip.octets()[0] >> 5 != 1)
            || (f.secondary6.is_some() && (f.primary6.is_none() || f.secondary6 == f.primary6))
        {
            return Err("invalid USB resolver");
        }
        Ok(Self {
            primary: f.primary,
            secondary: f.secondary,
            primary6: f.primary6,
            secondary6: f.secondary6,
        })
    }
}

impl Resolvers {
    pub fn ipv4(self) -> impl Iterator<Item = Ipv4Addr> {
        std::iter::once(self.primary).chain(self.secondary)
    }
    pub fn ipv6(self) -> impl Iterator<Item = Ipv6Addr> {
        self.primary6.into_iter().chain(self.secondary6)
    }
}

impl UsbShareDns {
    /// Single bounded token for the private IPC and the root-owned state file.
    pub fn name(self) -> String {
        fn optional(ip: Option<impl ToString>) -> String {
            ip.map_or_else(|| "-".to_owned(), |ip| ip.to_string())
        }
        match self {
            Self::Cloudflare => "cloudflare".into(),
            Self::Quad9 => "quad9".into(),
            Self::Custom(dns) => format!(
                "custom:{},{},{},{}",
                dns.primary,
                optional(dns.secondary),
                optional(dns.primary6),
                optional(dns.secondary6)
            ),
        }
    }
    pub fn from_name(value: &str) -> Option<Self> {
        fn optional<T: std::str::FromStr>(text: &str) -> Option<Option<T>> {
            if text == "-" {
                Some(None)
            } else {
                Some(Some(text.parse().ok()?))
            }
        }
        match value {
            "cloudflare" => Some(Self::Cloudflare),
            "quad9" => Some(Self::Quad9),
            _ if value.len() <= 119 => {
                let mut fields = value.strip_prefix("custom:")?.split(',');
                let data = Fields {
                    primary: fields.next()?.parse().ok()?,
                    secondary: optional(fields.next()?)?,
                    primary6: optional(fields.next()?)?,
                    secondary6: optional(fields.next()?)?,
                };
                let selected = Self::Custom(data.try_into().ok()?);
                (fields.next().is_none() && selected.name() == value).then_some(selected)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usb_share_dns_tokens_round_trip_without_losing_address_order() {
        for token in ["quad9","cloudflare","custom:192.168.50.1,-,-,-",
            "custom:10.8.0.1,10.8.0.2,2001:db8::dead,2001:db8::beef",
            "custom:223.254.255.254,222.255.255.254,2001:ffff:ffff:ffff:ffff:ffff:ffff:ffff,2fff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"]{
            assert_eq!(UsbShareDns::from_name(token).unwrap().name(),token);
        }
        for invalid in [
            "127.0.0.1",
            "0.0.0.0",
            "10.55.0.2",
            "169.254.3.5",
            "224.1.1.1",
            "255.255.255.255",
            "10.55.0.7",
            "127.1",
            "192.168.1.2\n1 quad9",
            "usb0",
            "--conf-file=/tmp/file",
        ] {
            assert!(UsbShareDns::from_name(&format!("custom:{invalid},-,-,-")).is_none());
        }
        for bad in [
            "custom:192.168.1.2,192.168.1.2,-,-",
            "custom:192.168.1.1,-,-,2001:db8::1",
            "custom:192.168.1.1,-,2001:db8::1,2001:db8::1",
            "custom:192.168.1.1,-,::1,-",
            "custom:192.168.1.1,-,fe80::1,-",
            "custom:192.168.1.1,-,fd00::1,-",
            "custom:192.168.1.1,-,2001:db8:0:0::1,-",
            "custom:192.168.1.1,-,-,-,x",
            "custom:192.168.1.1,-,-",
            "custom:192.168.1.1,-,-,-\n",
        ] {
            assert!(UsbShareDns::from_name(bad).is_none(), "{bad}");
        }
    }
}
