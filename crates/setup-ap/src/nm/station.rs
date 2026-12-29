// SPDX-License-Identifier: AGPL-3.0-only
//! A nested checkpoint tests STA then restores the same RAM-only AP; no save operation here.
use super::*;
use crate::channel::station::Failure;
use crate::station_commit::{CommitNetwork, CommitProvider};
use crate::station_trial::{StationCredentials, StationNetwork};
use futures_lite::{future::poll_once, StreamExt};
use sha2::{Digest, Sha256};
use std::sync::{
    atomic::{AtomicU32, Ordering},
    Mutex,
};

pub(super) struct Trial {
    checkpoint: Option<OwnedObjectPath>,
    profile: Option<OwnedObjectPath>,
    activation_requested: bool,
    fingerprint: [u8; 32],
    profiles_before: Vec<OwnedObjectPath>,
    persist_attempted: bool,
    committing: bool,
    /// Device state changes since just before activation. NM leaves FAILED at once and clears
    /// its StateReason, so polling the property alone would usually miss why it failed.
    changes: Option<tokio::sync::Mutex<zbus::MessageStream>>,
}
/// NM 1.36-1.46 `nm-device-wifi.c`/`nm-device.c`: a rejected key ends in NO_SECRETS because no
/// secret agent runs here; an unseen name ends in SSID_NOT_FOUND. Anything else stays unnamed.
fn failure_for(reason: u32) -> Option<Failure> {
    match reason {
        7 => Some(Failure::WrongPassword),
        53 => Some(Failure::NetworkNotFound),
        5 | 15..=17 => Some(Failure::NoAddress),
        11 => Some(Failure::TimedOut),
        _ => None,
    }
}
/// The furthest NM got when the window ran out.
fn failure_when_elapsed(state: u32) -> Option<Failure> {
    match state {
        40 | 50 => Some(Failure::TimedOut),
        60 => Some(Failure::WrongPassword),
        70..=100 => Some(Failure::NoAddress),
        _ => None,
    }
}
pub struct Session<'a> {
    nm: &'a mut NetworkManager,
    ap: &'a Credentials,
    committing: bool,
    failure: Mutex<Option<Failure>>,
    state: AtomicU32,
}
impl NetworkManager {
    pub fn station_trial<'a>(&'a mut self, ap: &'a Credentials) -> Result<Session<'a>> {
        if !self.retain_ap || self.refresh.is_some() {
            return Err(Error::Denied);
        }
        Ok(Session {
            nm: self,
            ap,
            committing: false,
            failure: Mutex::new(None),
            state: AtomicU32::new(0),
        })
    }
    async fn device_changes(&self) -> Result<zbus::MessageStream> {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .path(self.wifi.as_ref().ok_or(Error::Denied)?.as_str())
            .map_err(|_| Error::Invalid)?
            .interface(DEVICE)
            .map_err(|_| Error::Invalid)?
            .member("StateChanged")
            .map_err(|_| Error::Invalid)?
            .build();
        zbus::MessageStream::for_match_rule(rule, &self.connection, None)
            .await
            .map_err(|_| Error::Io)
    }
    async fn checkpoints(&self) -> Result<Vec<OwnedObjectPath>> {
        self.fence().await?;
        let p = self.properties(ROOT, NAME).await?;
        let paths: Vec<OwnedObjectPath> = p
            .get("Checkpoints")
            .ok_or(Error::Io)?
            .try_clone()
            .map_err(|_| Error::Io)?
            .try_into()
            .map_err(|_| Error::Io)?;
        if !paths_valid(&paths, "/org/freedesktop/NetworkManager/Checkpoint/", 2) {
            return Err(Error::Changed);
        }
        Ok(paths)
    }
    async fn trial_checkpoints(&self, require_inner: bool) -> Result<bool> {
        let paths = self.checkpoints().await?;
        let outer = self.checkpoint.as_ref().ok_or(Error::Denied)?;
        if !paths.contains(outer) {
            return Err(Error::Changed);
        }
        let inner = self.station.as_ref().and_then(|s| s.checkpoint.as_ref());
        if paths.iter().any(|p| p != outer && Some(p) != inner) {
            return Err(Error::Changed);
        }
        let present = inner.is_some_and(|p| paths.contains(p));
        if require_inner && !present {
            return Err(Error::Changed);
        }
        Ok(present)
    }
    pub(super) async fn ap_profile_intact(&self, ap: &Credentials) -> Result<()> {
        self.fence().await?;
        if !profile_matches(
            &self
                .get_settings(self.profile.as_ref().ok_or(Error::Denied)?)
                .await?,
            ap,
        )? {
            return Err(Error::Changed);
        }
        Ok(())
    }
}
impl CommitProvider for NetworkManager {
    fn commit_session<'a>(
        &'a mut self,
        ap: &'a Credentials,
    ) -> Result<impl CommitNetwork + Send + 'a> {
        if !self.retain_ap || self.refresh.is_some() {
            return Err(Error::Denied);
        }
        Ok(Session {
            nm: self,
            ap,
            committing: true,
            failure: Mutex::new(None),
            state: AtomicU32::new(0),
        })
    }
}
impl crate::station_trial::StationProvider for NetworkManager {
    fn station_session<'a>(
        &'a mut self,
        ap: &'a Credentials,
    ) -> Result<impl StationNetwork + Send + 'a> {
        self.station_trial(ap)
    }
}
fn fingerprint(c: &StationCredentials) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(c.uuid.as_bytes());
    h.update((c.ssid.len() as u64).to_be_bytes());
    h.update(c.ssid.as_bytes());
    h.update(c.passphrase.as_bytes());
    h.finalize().into()
}
pub(super) fn settings(c: &StationCredentials) -> Result<Settings> {
    Ok(HashMap::from([
        (
            "connection".into(),
            HashMap::from([
                ("id".into(), string("RustSimHub station test")),
                ("uuid".into(), string(&c.uuid)),
                ("type".into(), string("802-11-wireless")),
                ("interface-name".into(), string(INTERFACE)),
                ("autoconnect".into(), false.into()),
            ]),
        ),
        (
            "802-11-wireless".into(),
            HashMap::from([
                (
                    "ssid".into(),
                    OwnedValue::try_from(Value::from(c.ssid.as_bytes().to_vec()))
                        .map_err(|_| Error::Invalid)?,
                ),
                ("mode".into(), string("infrastructure")),
                ("hidden".into(), true.into()),
            ]),
        ),
        (
            "802-11-wireless-security".into(),
            HashMap::from([
                ("key-mgmt".into(), string("wpa-psk")),
                ("proto".into(), strings(vec!["rsn"])?),
                ("pairwise".into(), strings(vec!["ccmp"])?),
                ("group".into(), strings(vec!["ccmp"])?),
                ("psk".into(), string(&c.passphrase)),
                ("psk-flags".into(), 0u32.into()),
            ]),
        ),
        (
            "ipv4".into(),
            HashMap::from([
                ("method".into(), string("auto")),
                ("may-fail".into(), false.into()),
            ]),
        ),
        (
            "ipv6".into(),
            HashMap::from([
                ("method".into(), string("disabled")),
                ("never-default".into(), true.into()),
            ]),
        ),
    ]))
}
pub(super) fn saved_settings(c: &StationCredentials, enabled: bool) -> Result<Settings> {
    let mut s = settings(c)?;
    let connection = s.get_mut("connection").ok_or(Error::Io)?;
    connection.insert("id".into(), string("RustSimHub Wi-Fi"));
    connection.insert("autoconnect".into(), enabled.into());
    connection.insert("autoconnect-priority".into(), 50i32.into());
    Ok(s)
}
fn matches(s: &Settings, c: &StationCredentials) -> Result<bool> {
    matches_mode(s, c, false)
}
/// NM may elide connection.autoconnect at its documented TRUE default from
/// GetSettings. Explicit false remains false; a present value of another type
/// is still refused. Do not apply this default to unrelated boolean settings.
pub(super) fn autoconnect(connection: &Properties) -> Result<bool> {
    connection.get("autoconnect").map_or(Ok(true), |value| {
        bool::try_from(value).map_err(|_| Error::Io)
    })
}
fn matches_mode(s: &Settings, c: &StationCredentials, saved: bool) -> Result<bool> {
    matches_profile(
        s,
        &c.uuid,
        crate::station_trial::station_identity(&c.uuid, c.ssid.as_bytes()),
        saved,
    )
}
pub(super) fn matches_profile(
    s: &Settings,
    uuid: &str,
    identity: [u8; 32],
    saved: bool,
) -> Result<bool> {
    let conn = s.get("connection").ok_or(Error::Io)?;
    let wifi = s.get("802-11-wireless").ok_or(Error::Io)?;
    let security = s.get("802-11-wireless-security").ok_or(Error::Io)?;
    let ip = s.get("ipv4").ok_or(Error::Io)?;
    let ipv6 = s.get("ipv6").ok_or(Error::Io)?;
    let ssid: Vec<u8> = wifi
        .get("ssid")
        .ok_or(Error::Io)?
        .try_clone()
        .map_err(|_| Error::Io)?
        .try_into()
        .map_err(|_| Error::Io)?;
    let vector = |key: &str| -> Result<Vec<String>> {
        security
            .get(key)
            .ok_or(Error::Io)?
            .try_clone()
            .map_err(|_| Error::Io)?
            .try_into()
            .map_err(|_| Error::Io)
    };
    Ok(text(conn, "uuid")? == uuid
        && text(conn, "type")? == "802-11-wireless"
        && text(conn, "interface-name")? == INTERFACE
        && (!autoconnect(conn)? || saved)
        && text(conn, "id")?
            == if saved {
                "RustSimHub Wi-Fi"
            } else {
                "RustSimHub station test"
            }
        && (!saved
            || conn
                .get("autoconnect-priority")
                .and_then(|v| i32::try_from(v).ok())
                == Some(50))
        && text(wifi, "mode")? == "infrastructure"
        && boolean(wifi, "hidden")?
        && crate::station_trial::station_identity(uuid, &ssid) == identity
        && text(security, "key-mgmt")? == "wpa-psk"
        && security
            .get("psk-flags")
            .map_or(Ok(0), |v| u32::try_from(v).map_err(|_| Error::Io))?
            == 0
        && vector("proto")? == ["rsn"]
        && vector("pairwise")? == ["ccmp"]
        && vector("group")? == ["ccmp"]
        && text(ip, "method")? == "auto"
        && !boolean(ip, "may-fail")?
        && text(ipv6, "method")? == "disabled"
        && boolean(ipv6, "never-default")?)
}
impl StationNetwork for Session<'_> {
    async fn begin(&mut self, c: &StationCredentials) -> Result<()> {
        let nm = &mut self.nm;
        if nm.station.is_some() || !nm.ready(self.ap).await? {
            return Err(Error::Denied);
        }
        nm.trial_checkpoints(false).await?;
        let profiles_before = nm.connections().await?;
        for p in &profiles_before {
            let s = nm.get_settings(p).await?;
            let conn = s.get("connection").ok_or(Error::Io)?;
            let kind = text(conn, "type")?;
            if text(conn, "uuid")? == c.uuid
                || kind == "802-11-wireless"
                    && Some(p) != nm.profile.as_ref()
                    && Some(p) != nm.saved.as_ref()
                || kind == "gsm" && boolean(conn, "autoconnect")?
            {
                return Err(Error::Denied);
            }
        }
        // Diagnostics only: without it the trial still works, with a less specific result.
        let changes = nm.device_changes().await.ok().map(tokio::sync::Mutex::new);
        nm.station = Some(Trial {
            checkpoint: None,
            profile: None,
            activation_requested: false,
            fingerprint: fingerprint(c),
            profiles_before,
            persist_attempted: false,
            committing: self.committing,
            changes,
        });
        // Only this already-owned AP checkpoint may overlap. Never destroy another checkpoint.
        let cp: OwnedObjectPath = nm
            .proxy(ROOT, NAME)
            .await?
            .call(
                "CheckpointCreate",
                &(vec![nm.wifi.as_ref().ok_or(Error::Denied)?], 45u32, 8u32),
            )
            .await
            .map_err(|_| Error::Io)?;
        if !cp
            .as_str()
            .starts_with("/org/freedesktop/NetworkManager/Checkpoint/")
            || Some(&cp) == nm.checkpoint.as_ref()
        {
            return Err(Error::Changed);
        }
        nm.station.as_mut().ok_or(Error::Io)?.checkpoint = Some(cp);
        nm.trial_checkpoints(true).await?;
        if !nm.ready(self.ap).await? {
            return Err(Error::Changed);
        }
        nm.station.as_mut().ok_or(Error::Io)?.activation_requested = true;
        let (profile, active, _): (OwnedObjectPath, OwnedObjectPath, Properties) = nm
            .proxy(ROOT, NAME)
            .await?
            .call(
                "AddAndActivateConnection2",
                &(
                    settings(c)?,
                    nm.wifi.as_ref().ok_or(Error::Denied)?,
                    OwnedObjectPath::try_from("/").map_err(|_| Error::Invalid)?,
                    if self.committing {
                        // The final STA must survive this temporary worker's bus disconnect.
                        // Persist with autoconnect off until final handoff. Do not use
                        // DELETE_NEW_CONNECTIONS: it can delete unrelated interfaces' profiles.
                        HashMap::from([("persist", string("memory"))])
                    } else {
                        HashMap::from([
                            ("persist", string("memory")),
                            ("bind-activation", string("dbus-client")),
                        ])
                    },
                ),
            )
            .await
            .map_err(|_| Error::Io)?;
        if !profile
            .as_str()
            .starts_with("/org/freedesktop/NetworkManager/Settings/")
            || Some(&profile) == nm.profile.as_ref()
            || !active
                .as_str()
                .starts_with("/org/freedesktop/NetworkManager/ActiveConnection/")
        {
            return Err(Error::Changed);
        }
        nm.station.as_mut().ok_or(Error::Io)?.profile = Some(profile);
        nm.fence().await
    }
    async fn usable(&self, c: &StationCredentials) -> Result<bool> {
        self.candidate_usable(c, true).await
    }
    async fn restore_ap(&mut self, c: &StationCredentials) -> Result<()> {
        self.restore_candidate(c).await
    }
    fn window_elapsed(&mut self) {
        let state = self.state.load(Ordering::SeqCst);
        if let Some(reason) = failure_when_elapsed(state) {
            self.note(reason);
        }
    }
    fn failure(&self) -> Option<Failure> {
        self.failure.lock().ok().and_then(|v| *v)
    }
}
impl Session<'_> {
    fn note(&self, reason: Failure) {
        if let Ok(mut v) = self.failure.lock() {
            v.get_or_insert(reason);
        }
    }
    /// True once NM itself declared our activation failed; it never retries this candidate.
    async fn activation_failed(&self) -> bool {
        let Some(changes) = self.nm.station.as_ref().and_then(|s| s.changes.as_ref()) else {
            return false;
        };
        let mut changes = changes.lock().await;
        while let Some(Some(Ok(message))) = poll_once(changes.next()).await {
            let header = message.header();
            // Bus messages always carry a sender; accept only the NetworkManager we fenced.
            if header
                .sender()
                .is_some_and(|s| Some(s.as_str()) != self.nm.owner.as_ref().map(|o| o.as_str()))
            {
                continue;
            }
            if let Ok((120, _, reason)) = message.body().deserialize::<(u32, u32, u32)>() {
                if let Some(reason) = failure_for(reason) {
                    self.note(reason);
                }
                return true;
            }
        }
        false
    }
    async fn candidate_usable(&self, c: &StationCredentials, tracked: bool) -> Result<bool> {
        let nm = &self.nm;
        if tracked {
            nm.trial_checkpoints(true).await?;
            nm.ap_profile_intact(self.ap).await?;
        } else if !nm.checkpoints().await?.is_empty() {
            return Err(Error::Changed);
        }
        let s = nm.station.as_ref().ok_or(Error::Denied)?;
        if s.fingerprint != fingerprint(c) {
            return Err(Error::Changed);
        }
        let profile = s.profile.as_ref().ok_or(Error::Denied)?;
        let settings = nm.get_settings(profile).await?;
        if !matches(&settings, c)? && !(s.persist_attempted && matches_mode(&settings, c, true)?) {
            return Err(Error::Changed);
        }
        let device = nm
            .properties(nm.wifi.as_ref().ok_or(Error::Denied)?.as_str(), DEVICE)
            .await?;
        if self.activation_failed().await {
            return Err(Error::Denied);
        }
        let state = number(&device, "State")?;
        self.state.store(state, Ordering::SeqCst);
        if state != 100 {
            return Ok(false);
        }
        let active = path(&device, "ActiveConnection")?;
        if !active
            .as_str()
            .starts_with("/org/freedesktop/NetworkManager/ActiveConnection/")
        {
            return Err(Error::Changed);
        }
        if path(
            &nm.properties(
                active.as_str(),
                "org.freedesktop.NetworkManager.Connection.Active",
            )
            .await?,
            "Connection",
        )? != *profile
            || number(
                &nm.properties(nm.wifi.as_ref().ok_or(Error::Denied)?.as_str(), WIRELESS)
                    .await?,
                "Mode",
            )? != 2
        {
            return Err(Error::Changed);
        }
        let ip = path(&device, "Ip4Config")?;
        if ip.as_str() == "/" {
            return Ok(false);
        }
        if !ip
            .as_str()
            .starts_with("/org/freedesktop/NetworkManager/IP4Config/")
        {
            return Err(Error::Changed);
        }
        let rows = addresses(
            &nm.properties(ip.as_str(), "org.freedesktop.NetworkManager.IP4Config")
                .await?,
        )?;
        if rows.len() > 16 {
            return Err(Error::Invalid);
        }
        let mut usable = false;
        for row in rows {
            let ip = text(&row, "address")?
                .parse::<Ipv4Addr>()
                .map_err(|_| Error::Invalid)?;
            let prefix = number(&row, "prefix")?;
            if prefix == 0 || subnet_conflict(&ip.to_string(), prefix)? {
                self.note(Failure::SubnetConflict);
                return Err(Error::Changed);
            }
            usable |= !ip.is_unspecified()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_multicast()
                && !ip.is_broadcast();
        }
        nm.fence().await?;
        Ok(usable)
    }
    async fn restore_candidate(&mut self, c: &StationCredentials) -> Result<()> {
        let nm = &mut self.nm;
        nm.fence().await?;
        let Some(trial) = nm.station.as_ref() else {
            return if nm.ready(self.ap).await? {
                Ok(())
            } else {
                Err(Error::Changed)
            };
        };
        if trial.fingerprint != fingerprint(c) {
            return Err(Error::Changed);
        }
        let activated = trial.activation_requested;
        let persisted = trial.persist_attempted;
        let profiles_before = trial.profiles_before.clone();
        let inner = trial.checkpoint.clone();
        let present = nm.trial_checkpoints(false).await?;
        nm.ap_profile_intact(self.ap).await?;
        if present {
            let cp = inner.as_ref().ok_or(Error::Denied)?;
            let results: HashMap<String, u32> = nm
                .proxy(ROOT, NAME)
                .await?
                .call("CheckpointRollback", &(cp,))
                .await
                .map_err(|_| Error::Io)?;
            if results.len() != 1
                || results.get(nm.wifi.as_ref().ok_or(Error::Denied)?.as_str()) != Some(&0)
            {
                return Err(Error::Changed);
            }
            if nm.trial_checkpoints(false).await? {
                let _: () = nm
                    .proxy(ROOT, NAME)
                    .await?
                    .call("CheckpointDestroy", &(cp,))
                    .await
                    .map_err(|_| Error::Io)?;
            }
        }
        // Allow NM's rollback activation to complete; never blindly reactivate on a lost reply.
        tokio::time::timeout(std::time::Duration::from_secs(4), async {
            loop {
                if nm.ready(self.ap).await? {
                    return Ok::<(), Error>(());
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        })
        .await
        .map_err(|_| Error::Busy)??;
        let mut candidates = Vec::new();
        for p in nm.connections().await? {
            let s = nm.get_settings(&p).await?;
            if !profiles_before.contains(&p)
                && text(s.get("connection").ok_or(Error::Io)?, "uuid")? != c.uuid
            {
                return Err(Error::Changed);
            }
            if text(s.get("connection").ok_or(Error::Io)?, "uuid")? == c.uuid {
                if !activated || (!matches(&s, c)? && !(persisted && matches_mode(&s, c, true)?)) {
                    return Err(Error::Changed);
                }
                candidates.push(p);
            }
        }
        if candidates.len() > 1 {
            return Err(Error::Changed);
        }
        for p in candidates {
            nm.fence().await?;
            let _: () = nm
                .proxy(p.as_str(), SETTING)
                .await?
                .call("Delete", &())
                .await
                .map_err(|_| Error::Io)?;
        }
        let after = nm.connections().await?;
        if after.len() != profiles_before.len()
            || after.iter().any(|p| !profiles_before.contains(p))
        {
            return Err(Error::Changed);
        }
        for p in after {
            if text(
                nm.get_settings(&p)
                    .await?
                    .get("connection")
                    .ok_or(Error::Io)?,
                "uuid",
            )? == c.uuid
            {
                return Err(Error::Changed);
            }
        }
        if nm.trial_checkpoints(false).await? || !nm.ready(self.ap).await? {
            return Err(Error::Changed);
        }
        nm.station = None;
        Ok(())
    }
}

impl NetworkManager {
    /// Both durable writes use the exact same profile and flags. The first is
    /// deliberately dormant until the two checkpoints have been removed.
    pub(super) async fn write_station_profile(
        &self,
        profile: &OwnedObjectPath,
        credentials: &StationCredentials,
        enabled: bool,
    ) -> Result<()> {
        self.fence().await?;
        let _: Properties = self
            .proxy(profile.as_str(), SETTING)
            .await?
            .call(
                "Update2",
                &(
                    saved_settings(credentials, enabled)?,
                    1u32,
                    Properties::new(),
                ),
            )
            .await
            .map_err(|_| Error::Io)?;
        self.fence().await
    }
}
impl CommitNetwork for Session<'_> {
    async fn persist(&mut self, c: &StationCredentials) -> Result<()> {
        if !self.committing || !self.candidate_usable(c, true).await? {
            return Err(Error::Denied);
        }
        let nm = &mut self.nm;
        let trial = nm.station.as_mut().ok_or(Error::Denied)?;
        if !trial.committing || trial.persist_attempted {
            return Err(Error::Denied);
        }
        trial.persist_attempted = true;
        let profile = trial.profile.clone().ok_or(Error::Denied)?;
        nm.write_station_profile(&profile, c, false).await?;
        self.saved(c, false).await?;
        if !self.candidate_usable(c, true).await? {
            return Err(Error::Changed);
        }
        Ok(())
    }
    async fn finish<A: crate::transaction::Gate + Sync>(
        &mut self,
        c: &StationCredentials,
        gate: &A,
    ) -> Result<()> {
        if !self.committing {
            return Err(Error::Denied);
        }
        self.saved(c, false).await?;
        if !self.candidate_usable(c, true).await? {
            return Err(Error::Changed);
        }
        gate.check().await?;
        let nm = &mut self.nm;
        let trial = nm.station.as_ref().ok_or(Error::Denied)?;
        let inner = trial.checkpoint.clone().ok_or(Error::Denied)?;
        let outer = nm.checkpoint.clone().ok_or(Error::Denied)?;
        let ap_profile = nm.profile.clone().ok_or(Error::Denied)?;
        let candidate = trial.profile.clone().ok_or(Error::Denied)?;
        let before = trial.profiles_before.clone();
        if !before.contains(&ap_profile) {
            return Err(Error::Changed);
        }
        // Keep the inner automatic AP rollback timer until the final commit point.
        let _: () = nm
            .proxy(ROOT, NAME)
            .await?
            .call("CheckpointDestroy", &(&outer,))
            .await
            .map_err(|_| Error::Io)?;
        nm.fence().await?;
        if nm.checkpoints().await? != [inner.clone()] {
            return Err(Error::Changed);
        }
        gate.check().await?;
        let _: () = nm
            .proxy(ROOT, NAME)
            .await?
            .call("CheckpointDestroy", &(&inner,))
            .await
            .map_err(|_| Error::Io)?;
        nm.fence().await?;
        if !nm.checkpoints().await?.is_empty() {
            return Err(Error::Changed);
        }
        // A crash before this last step leaves a dormant saved profile. Only the
        // explicit final handoff enables reconnect; no broad profile-deletion flag.
        gate.check().await?;
        let profile = nm
            .station
            .as_ref()
            .and_then(|s| s.profile.as_ref())
            .ok_or(Error::Denied)?;
        nm.write_station_profile(profile, c, true).await?;
        let saved = nm.properties(profile.as_str(), SETTING).await?;
        let saved_profile = nm.get_settings(profile).await?;
        if boolean(&saved, "Unsaved")?
            || number(&saved, "Flags")? & 4 != 0
            || !matches_mode(&saved_profile, c, true)?
            || !autoconnect(&saved_profile["connection"])?
        {
            return Err(Error::Changed);
        }
        nm.ap_profile_intact(self.ap).await?;
        let _: () = nm
            .proxy(ap_profile.as_str(), SETTING)
            .await?
            .call("Delete", &())
            .await
            .map_err(|_| Error::Io)?;
        let actual = nm.connections().await?;
        let expected: Vec<_> = before
            .into_iter()
            .filter(|p| p != &ap_profile)
            .chain([candidate])
            .collect();
        if actual.len() != expected.len() || actual.iter().any(|p| !expected.contains(p)) {
            return Err(Error::Changed);
        }
        self.saved(c, true).await?;
        if !self.candidate_usable(c, false).await? {
            return Err(Error::Changed);
        }
        self.nm.station = None;
        self.nm.profile = None;
        self.nm.checkpoint = None;
        Ok(())
    }
}
impl Session<'_> {
    async fn saved(&self, c: &StationCredentials, enabled: bool) -> Result<()> {
        let nm = &self.nm;
        let trial = nm.station.as_ref().ok_or(Error::Denied)?;
        if !trial.committing || !trial.persist_attempted || trial.fingerprint != fingerprint(c) {
            return Err(Error::Denied);
        }
        let p = trial.profile.as_ref().ok_or(Error::Denied)?;
        let settings = nm.get_settings(p).await?;
        if !matches_mode(&settings, c, true)? || autoconnect(&settings["connection"])? != enabled {
            return Err(Error::Changed);
        }
        let properties = nm.properties(p.as_str(), SETTING).await?;
        if boolean(&properties, "Unsaved")? || number(&properties, "Flags")? & 4 != 0 {
            return Err(Error::Changed);
        }
        nm.fence().await
    }
}

#[cfg(test)]
mod defaults_tests {
    use super::*;

    #[test]
    fn only_missing_autoconnect_uses_true_and_explicit_false_and_bad_types_are_preserved() {
        assert_eq!(autoconnect(&Properties::new()), Ok(true));
        assert_eq!(
            autoconnect(&HashMap::from([("autoconnect".into(), true.into())])),
            Ok(true)
        );
        assert_eq!(
            autoconnect(&HashMap::from([("autoconnect".into(), false.into())])),
            Ok(false)
        );
        assert!(autoconnect(&HashMap::from([("autoconnect".into(), 1u32.into())])).is_err());
        assert!(autoconnect(&HashMap::from([("autoconnect".into(), string("true"))])).is_err());
    }
}
