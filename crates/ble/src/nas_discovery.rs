// SPDX-License-Identifier: AGPL-3.0-only
//! RustSimHub candidate facts for NasSimHub's unbound-device discovery.
use crate::bluez_control::{BluezControl, CallbackScope};
use std::{collections::HashMap, fs, io, net::Ipv4Addr, process::Command, time::Duration};
use tokio::{sync::Notify, time::timeout};
use zbus::{
    fdo::DBusProxy,
    message::Header,
    names::BusName,
    zvariant::{ObjectPath, Value},
    Connection, Proxy,
};

pub const SERVICE_DATA_UUID: &str = "0beeef82-8c73-4fc4-a420-28ae354ccee4";
const ADVERT_PATH: &str = "/org/rustsimhub/nas/discovery";
const BUS_TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Debug, PartialEq, Eq)]
struct Facts {
    wifi: Option<Ipv4Addr>,
    capacity_mib: Option<u16>,
    slot: Option<u8>,
    firmware_version: Option<u16>,
}

impl Facts {
    fn read() -> Self {
        let wifi = Command::new("/usr/sbin/ip")
            .args([
                "-j", "-4", "addr", "show", "dev", "wlan0", "scope", "global",
            ])
            .output()
            .ok()
            .filter(|value| value.status.success())
            .and_then(|value| parse_wifi(&value.stdout));
        let capacity_mib = fs::read_to_string("/sys/class/block/mmcblk0/size")
            .ok()
            .and_then(|value| parse_capacity(&value));
        let slot = fs::read_to_string("/run/initramfs/rustsimhub-ab-boot")
            .ok()
            .and_then(|value| parse_slot(&value));
        Self {
            wifi,
            capacity_mib,
            slot,
            firmware_version: fs::read("/run/rustsimhub-app/selected/manifest.json")
                .ok()
                .and_then(|value| parse_firmware_version(&value)),
        }
    }

    fn payload(&self) -> [u8; 10] {
        let [high, low] = self.capacity_mib.unwrap_or(0).to_be_bytes();
        let [a, b, c, d] = self.wifi.unwrap_or(Ipv4Addr::UNSPECIFIED).octets();
        let [vh, vl] = self.firmware_version.unwrap_or(0).to_be_bytes();
        [1, a, b, c, d, high, low, self.slot.unwrap_or(0), vh, vl]
    }
}

fn parse_firmware_version(raw: &[u8]) -> Option<u16> {
    let value: serde_json::Value = serde_json::from_slice(raw).ok()?;
    let version = u16::try_from(value.get("epoch")?.as_u64()?).ok()?;
    (version > 0).then_some(version)
}

fn parse_wifi(raw: &[u8]) -> Option<Ipv4Addr> {
    let value: serde_json::Value = serde_json::from_slice(raw).ok()?;
    let rows = value.as_array()?;
    let [device] = rows.as_slice() else {
        return None;
    };
    device.get("addr_info")?.as_array()?.iter().find_map(|row| {
        if row["family"].as_str()? != "inet" || row["scope"].as_str()? != "global" {
            return None;
        }
        let ip: Ipv4Addr = row["local"].as_str()?.parse().ok()?;
        (!ip.is_unspecified()
            && !ip.is_loopback()
            && !ip.is_multicast()
            && !ip.is_link_local()
            && !ip.is_broadcast())
        .then_some(ip)
    })
}

fn parse_capacity(raw: &str) -> Option<u16> {
    let sectors = raw.trim().parse::<u64>().ok()?;
    let mib = u16::try_from(sectors / 2048).ok()?;
    (mib != 0).then_some(mib)
}

fn parse_slot(raw: &str) -> Option<u8> {
    let mut fields = raw.split_ascii_whitespace();
    let slot = match fields.next()? {
        "A" => b'A',
        "B" => b'B',
        _ => return None,
    };
    let _: u64 = fields.next()?.parse().ok()?;
    match (fields.next()?, fields.next()) {
        ("stable" | "trial" | "fallback", None) => Some(slot),
        _ => None,
    }
}

struct Advertisement {
    facts: [u8; 10],
    scope: CallbackScope,
    released: std::sync::Arc<Notify>,
}

#[zbus::interface(name = "org.bluez.LEAdvertisement1")]
impl Advertisement {
    #[zbus(property, name = "Type")]
    fn kind(&self) -> &str {
        "peripheral"
    }

    #[zbus(property)]
    fn service_data(&self) -> HashMap<&str, Value<'_>> {
        HashMap::from([(SERVICE_DATA_UUID, Value::from(self.facts.to_vec()))])
    }

    async fn release(&self, #[zbus(header)] header: Header<'_>) -> zbus::fdo::Result<()> {
        self.scope
            .check_sender(header.sender().map(|v| v.as_str()))
            .await
            .map_err(|_| zbus::fdo::Error::AccessDenied("invalid advertisement owner".into()))?;
        self.released.notify_one();
        Ok(())
    }
}

/// Serve discovery independently of the bonded business profile. Caller owns the
/// NasSimHub mode and unbound-state decision. The D-Bus connection is dedicated.
async fn serve(control: &BluezControl) -> std::result::Result<(), Box<dyn std::error::Error>> {
    control
        .check_current()
        .await
        .map_err(|_| io::Error::other("BlueZ unavailable"))?;
    let connection = control.connection();
    let released = std::sync::Arc::new(Notify::new());
    connection
        .object_server()
        .at(
            ADVERT_PATH,
            Advertisement {
                facts: Facts::read().payload(),
                scope: control.callback_scope(),
                released: released.clone(),
            },
        )
        .await?;
    let manager = Proxy::new(
        &connection,
        control.owner(),
        "/org/bluez/hci0",
        "org.bluez.LEAdvertisingManager1",
    )
    .await?;
    let path = ObjectPath::try_from(ADVERT_PATH)?;
    let options = HashMap::<&str, Value<'_>>::new();
    timeout(
        BUS_TIMEOUT,
        manager.call::<_, _, ()>("RegisterAdvertisement", &(&path, options)),
    )
    .await??;
    let mut stop = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        _ = stop.recv() => {}
        _ = released.notified() => return Err(io::Error::other("BlueZ removed NasSimHub discovery").into()),
        _ = control.wait_owner_loss() => return Err(io::Error::other("BlueZ ownership changed").into()),
    }
    if control.check_current().await.is_ok() {
        timeout(
            BUS_TIMEOUT,
            manager.call::<_, _, ()>("UnregisterAdvertisement", &(&path,)),
        )
        .await??;
    }
    Ok(())
}

/// Diagnostic discovery entry point. Production activation belongs to the mode broker.
pub async fn run() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::system().await?;
    let bus = DBusProxy::new(&connection).await?;
    let owner = timeout(
        BUS_TIMEOUT,
        bus.get_name_owner(BusName::try_from("org.bluez")?),
    )
    .await??;
    let control = BluezControl::bind(
        connection,
        owner.as_str(),
        crate::bluez_control::Adapter::Hci0,
    )
    .await
    .map_err(|_| io::Error::other("BlueZ unavailable"))?;
    serve(&control).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_packet_uses_wifi_disk_sectors_and_the_running_slot() {
        let wifi =
            br#"[{"addr_info":[{"family":"inet","scope":"global","local":"192.168.1.42"}]}]"#;
        let facts = Facts {
            wifi: parse_wifi(wifi),
            capacity_mib: parse_capacity("7634944\n"),
            slot: parse_slot("B 10 stable"),
            firmware_version: parse_firmware_version(br#"{"epoch":132}"#),
        };
        assert_eq!(facts.payload(), [1, 192, 168, 1, 42, 14, 144, b'B', 0, 132]);
        assert_eq!(parse_slot("A 11 trial"), Some(b'A'));
    }

    #[test]
    fn invalid_or_missing_facts_are_explicitly_unknown() {
        assert_eq!(parse_slot("B stale trial"), None);
        assert_eq!(parse_capacity("0"), None);
        assert_eq!(parse_capacity("999999999"), None);
        assert_eq!(
            parse_wifi(
                br#"[{"addr_info":[{"family":"inet","scope":"global","local":"127.0.0.1"}]}]"#
            ),
            None
        );
        assert_eq!(
            Facts {
                wifi: None,
                capacity_mib: None,
                slot: None,
                firmware_version: None,
            }
            .payload(),
            [1, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
    }
}
