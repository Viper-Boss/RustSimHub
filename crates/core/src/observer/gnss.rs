// SPDX-License-Identifier: AGPL-3.0-only
//! Owner-only capability flags. No coordinates, fixes, or receiver control.
use super::{watch, Metrics, Snapshot, SERVICE};
use rustsimhub_auth::{Auth, Error, Result};
use rustsimhub_policy::Principal;
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{sync::Semaphore, time::timeout};
use zbus::{proxy::CacheProperties, zvariant::OwnedObjectPath, Connection};

// MMModemLocationSource in ModemManager-enums.h. In particular, 3GPP
// cell identity and assisted GPS modes alone are not GPS output streams.
const RAW: u32 = 1 << 1;
const NMEA: u32 = 1 << 2;
const UNMANAGED: u32 = 1 << 4;
const GPS: u32 = RAW | NMEA | UNMANAGED;
static READERS: Semaphore = Semaphore::const_new(2);

#[derive(Clone)]
pub(super) struct Source {
    connection: Connection,
    owner: String,
    modem: OwnedObjectPath,
    guard: tokio::sync::watch::Receiver<watch::Notice>,
    fence: u64,
    seen: Instant,
}

impl Source {
    pub(super) fn new(
        connection: &Connection,
        snapshot: &Snapshot,
        guard: tokio::sync::watch::Receiver<watch::Notice>,
        fence: u64,
    ) -> Self {
        Self {
            connection: connection.clone(),
            owner: snapshot.owner.clone(),
            modem: snapshot.modem.clone(),
            guard,
            fence,
            seen: Instant::now(),
        }
    }

    fn current(&self) -> bool {
        self.seen.elapsed() < Duration::from_secs(15) && watch::valid(&self.guard, self.fence)
    }

    async fn read(&self) -> zbus::Result<Value> {
        let bus = zbus::fdo::DBusProxy::builder(&self.connection)
            .cache_properties(CacheProperties::No)
            .build()
            .await?;
        if !self.current() || bus.get_name_owner(SERVICE.try_into()?).await?.as_str() != self.owner
        {
            return Ok(unavailable());
        }
        // The default proxy cache can fetch unrelated properties. Only issue
        // three named reads to the unique owner captured by the observer.
        let proxy = zbus::proxy::Builder::<zbus::Proxy<'_>>::new(&self.connection)
            .destination(self.owner.as_str())?
            .path(self.modem.as_str())?
            .interface("org.freedesktop.ModemManager1.Modem.Location")?
            .cache_properties(CacheProperties::No)
            .build()
            .await?;
        let capabilities = proxy.get_property::<u32>("Capabilities").await?;
        let enabled = proxy.get_property::<u32>("Enabled").await?;
        let refresh = proxy.get_property::<u32>("GpsRefreshRate").await.ok();
        if bus.get_name_owner(SERVICE.try_into()?).await?.as_str() != self.owner || !self.current()
        {
            return Ok(unavailable());
        }
        Ok(flags(capabilities, enabled, refresh))
    }
}

fn unavailable() -> Value {
    json!({"schema":1,"available":false})
}

fn flags(capabilities: u32, enabled: u32, refresh: Option<u32>) -> Value {
    if enabled & GPS & !capabilities != 0 {
        return unavailable();
    }
    json!({
        "schema":1, "available":true,
        "raw":capabilities & RAW != 0, "raw_enabled":enabled & RAW != 0,
        "nmea":capabilities & NMEA != 0, "nmea_enabled":enabled & NMEA != 0,
        "unmanaged":capabilities & UNMANAGED != 0, "unmanaged_enabled":enabled & UNMANAGED != 0,
        "refresh_seconds":refresh,
    })
}

async fn owner(auth: Arc<Mutex<Auth>>, token: String) -> Result<Principal> {
    tokio::task::spawn_blocking(move || {
        auth.try_lock()
            .map_err(|_| Error::Busy)?
            .owner_session(&token)
    })
    .await
    .map_err(|_| Error::Busy)?
}

pub(crate) async fn authorized(
    auth: Arc<Mutex<Auth>>,
    token: String,
    metrics: Option<&Metrics>,
) -> Result<Value> {
    let before = owner(auth.clone(), token.clone()).await?;
    let _slot = READERS.try_acquire().map_err(|_| Error::Busy)?;
    let source = metrics.and_then(|m| m.lock().ok()?.gnss_source.clone());
    let value = match source.as_ref() {
        Some(source) => timeout(Duration::from_secs(3), source.read())
            .await
            .ok()
            .and_then(|v| v.ok())
            .unwrap_or_else(unavailable),
        None => unavailable(),
    };
    if owner(auth, token).await? != before {
        return Err(Error::Forbidden);
    }
    Ok(if source.as_ref().is_some_and(Source::current) {
        value
    } else {
        unavailable()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn gnss_masks_keep_cell_only_and_inconsistent_states_distinct() {
        assert_eq!(
            flags(103, 0, Some(30)),
            json!({"schema":1,"available":true,"raw":true,"raw_enabled":false,
                "nmea":true,"nmea_enabled":false,"unmanaged":false,"unmanaged_enabled":false,
                "refresh_seconds":30})
        );
        assert_eq!(
            flags(1, 1, None),
            json!({"schema":1,"available":true,"raw":false,"raw_enabled":false,
                "nmea":false,"nmea_enabled":false,"unmanaged":false,"unmanaged_enabled":false,
                "refresh_seconds":null})
        );
        for mask in [RAW, NMEA, UNMANAGED] {
            assert_eq!(flags(GPS ^ mask, mask, None), unavailable());
        }
        assert_eq!(flags(GPS, UNMANAGED, None)["unmanaged_enabled"], true);
    }

    // A fixture-only sentinel property detects unintended bulk reads.
    struct Fixture(Arc<AtomicU32>);
    #[zbus::interface(name = "org.freedesktop.ModemManager1.Modem.Location")]
    impl Fixture {
        #[zbus(property)]
        fn capabilities(&self) -> u32 {
            RAW | NMEA
        }
        #[zbus(property)]
        fn enabled(&self) -> u32 {
            NMEA
        }
        #[zbus(property)]
        fn sentinel(&self) -> u32 {
            self.0.fetch_add(1, Ordering::SeqCst)
        }
    }

    #[tokio::test]
    async fn gnss_reads_only_named_flags_and_rejects_stale_observer() {
        let (server, connection, _) = super::super::checks::peers().await;
        let (tx, guard) = tokio::sync::watch::channel(watch::Notice::default());
        let mut source = Source {
            connection,
            owner: ":1.20".into(),
            modem: "/org/freedesktop/ModemManager1/Modem/0".try_into().unwrap(),
            guard,
            fence: 0,
            seen: Instant::now(),
        };
        assert!(source.read().await.is_err());
        let counter = Arc::new(AtomicU32::new(0));
        server
            .object_server()
            .at(source.modem.clone(), Fixture(counter.clone()))
            .await
            .unwrap();
        let initial = counter.load(Ordering::SeqCst);
        assert_eq!(source.read().await.unwrap(), flags(RAW | NMEA, NMEA, None));
        assert_eq!(initial, counter.load(Ordering::SeqCst));
        let stats = super::super::Stats {
            gnss_source: Some(source.clone()),
            ..Default::default()
        };
        assert!(serde_json::to_value(stats)
            .unwrap()
            .get("gnss_source")
            .is_none());
        source.owner = ":1.22".into();
        assert_eq!(source.read().await.unwrap(), unavailable());
        source.owner = ":1.20".into();
        source.seen = Instant::now() - Duration::from_secs(16);
        assert_eq!(source.read().await.unwrap(), unavailable());
        source.seen = Instant::now();
        tx.send_modify(|notice| notice.fence += 1);
        assert_eq!(source.read().await.unwrap(), unavailable());
    }
}
