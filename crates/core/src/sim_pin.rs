// SPDX-License-Identifier: AGPL-3.0-only
//! The root broker grants only the fixed SIM SendPin operation to the Core UID.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io,
    os::{
        linux::net::SocketAddrExt,
        unix::{fs::DirBuilderExt, net::SocketAddr},
    },
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};
use zeroize::Zeroizing;

pub(crate) const SOCKET: &[u8] = b"rustsimhub-sim-pin-v1";
const MM: &str = "org.freedesktop.ModemManager1";
const MODEM: &str = "org.freedesktop.ModemManager1.Modem";
const SIM: &str = "org.freedesktop.ModemManager1.Sim";
const PIN: u32 = 2;
const PUK: u32 = 4;
const LOCKED: i32 = 2;
fn core_uid() -> Result<u32> {
    let output = std::process::Command::new("/usr/bin/getent")
        .args(["passwd", "rustsimhub-core"])
        .output()?;
    if !output.status.success() {
        return Err("missing Core user".into());
    }
    std::str::from_utf8(&output.stdout)?
        .split(':')
        .nth(2)
        .and_then(|s| s.parse().ok())
        .filter(|uid| *uid != 0)
        .ok_or_else(|| "invalid Core user".into())
}
const SAVED: &str = "/var/lib/rustsimhub/rustsimhub-v1/system/sim-pin";

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Clone, Eq, PartialEq)]
struct Target {
    owner: String,
    sim: OwnedObjectPath,
    iccid: Option<[u8; 32]>,
    lock: u32,
    state: i32,
    retries: Option<u32>,
}

impl Target {
    fn pin_required(&self) -> bool {
        self.lock == PIN && self.state == LOCKED
    }
    fn unlocked(&self) -> bool {
        matches!(self.lock, 1 | 3 | 5) && (3..=11).contains(&self.state)
    }
}

async fn target(conn: &zbus::Connection) -> Result<Option<Target>> {
    let bus = zbus::fdo::DBusProxy::new(conn).await?;
    let owner = bus.get_name_owner(MM.try_into()?).await?.to_string();
    let objects =
        zbus::fdo::ObjectManagerProxy::new(conn, owner.as_str(), "/org/freedesktop/ModemManager1")
            .await?
            .get_managed_objects()
            .await?;
    if objects.len() > 4224 {
        return Err("object limit".into());
    }
    let mut modems = objects.values().filter_map(|v| v.get(MODEM));
    let Some(p) = modems.next() else {
        return Ok(None);
    };
    if modems.next().is_some() {
        return Err("ambiguous modem".into());
    }
    let property = |name| p.get(name).ok_or("missing modem property");
    let sim = OwnedObjectPath::try_from(property("Sim")?.try_clone()?)?;
    if sim.as_str() == "/" {
        return Ok(None);
    }
    let lock = u32::try_from(property("UnlockRequired")?)?;
    let state = i32::try_from(property("State")?)?;
    let retries = p
        .get("UnlockRetries")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v: OwnedValue| HashMap::<u32, u32>::try_from(v).ok())
        .and_then(|v| v.get(&PIN).copied())
        .filter(|v| *v <= 10);
    let object = zbus::Proxy::new(conn, owner.as_str(), sim.as_str(), SIM).await?;
    let iccid = object
        .get_property::<String>("SimIdentifier")
        .await
        .ok()
        .and_then(|v| {
            let secret = Zeroizing::new(v);
            rustsimhub_domain::canonical_sim_identifier(&secret)
                .map(|id| Sha256::digest(Zeroizing::new(id).as_bytes()).into())
        });
    Ok(Some(Target {
        owner,
        sim,
        iccid,
        lock,
        state,
        retries,
    }))
}

async fn send_pin(conn: &zbus::Connection, expected: &Target, pin: &str) -> Result<()> {
    // A stale result or service restart is never a reason to submit the PIN again.
    if target(conn).await?.as_ref() != Some(expected) || !expected.pin_required() {
        return Err("SIM changed".into());
    }
    let object =
        zbus::Proxy::new(conn, expected.owner.as_str(), expected.sim.as_str(), SIM).await?;
    object.call::<_, _, ()>("SendPin", &(pin,)).await?;
    Ok(())
}

fn valid_pin(pin: &str) -> bool {
    (4..=8).contains(&pin.len()) && pin.bytes().all(|c| c.is_ascii_digit())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Saved<'a> {
    card: [u8; 32],
    #[serde(borrow)]
    pin: &'a str,
    pending: bool,
    #[serde(borrow)]
    boot: &'a str,
}

fn read_saved(path: &Path) -> Result<Option<Zeroizing<Vec<u8>>>> {
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return match path.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            _ => Err("invalid SIM PIN state".into()),
        };
    }
    Ok(Some(rustsimhub_auth::read_private(path, 512)?))
}

fn save(path: &Path, entry: &Saved<'_>) -> Result<()> {
    let raw = Zeroizing::new(serde_json::to_vec(entry)?);
    let temporary = path.with_file_name("profile.next");
    let dir = path.parent().ok_or("invalid SIM PIN directory")?;
    match std::fs::remove_file(&temporary) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    rustsimhub_auth::write_private_new(&temporary, &raw)?;
    std::fs::rename(&temporary, path)?;
    std::fs::File::open(dir)?.sync_all()?;
    Ok(())
}

fn auto_ready(t: &Target, saved: &Saved<'_>, boot: &str) -> bool {
    t.pin_required()
        && t.retries.is_some_and(|r| r >= 3)
        && t.iccid == Some(saved.card)
        && valid_pin(saved.pin)
        && !saved.pending
        && saved.boot != boot
}

async fn auto_unlock(profile: &Path, boot: &str) -> Result<()> {
    let Some(raw) = read_saved(profile)? else {
        return Ok(());
    };
    let mut saved: Saved<'_> = serde_json::from_slice(&raw)?;
    if saved.pending || saved.boot == boot {
        return Ok(());
    }
    let conn = zbus::Connection::system().await?;
    let Some(target) = target(&conn).await? else {
        return Ok(());
    };
    if !auto_ready(&target, &saved, boot) {
        return Ok(());
    }
    // Persist the attempt before the hardware call. A failed, interrupted or
    // unconfirmed attempt stays disabled, including after another reboot.
    saved.boot = boot;
    saved.pending = true;
    save(profile, &saved)?;
    send_pin(&conn, &target, saved.pin).await?;
    saved.pending = false;
    save(profile, &saved)?;
    Ok(())
}

async fn command(line: &str, profile: &Path) -> Result<Value> {
    if line == "D" {
        match std::fs::remove_file(profile) {
            Ok(()) => std::fs::File::open(profile.parent().ok_or("invalid SIM PIN directory")?)?
                .sync_all()?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        return Ok(json!({"ok":true}));
    }
    let conn = zbus::Connection::system().await?;
    let t = target(&conn).await?;
    if line == "S" {
        let raw = read_saved(profile)?;
        let saved: Option<Saved<'_>> = raw
            .as_deref()
            .map(|r| serde_json::from_slice(r))
            .transpose()?;
        let auto = match (&saved, &t) {
            (None, _) => "off",
            (Some(s), Some(t)) if t.iccid == Some(s.card) && s.pending => "paused",
            (Some(s), Some(t)) if t.iccid == Some(s.card) => "on",
            _ => "other_sim",
        };
        let state = match &t {
            Some(t) if t.pin_required() => "pin",
            Some(t) if t.lock == PUK => "puk",
            Some(t) if t.unlocked() => "unlocked",
            Some(_) => "unavailable",
            None => "absent",
        };
        return Ok(
            json!({"state":state,"retries":t.as_ref().filter(|t| t.pin_required()).and_then(|t|t.retries),
            "can_save":t.as_ref().is_some_and(|t|t.unlocked()&&t.iccid.is_some()), "auto":auto}),
        );
    }
    let (action, pin) = line.split_once(' ').ok_or("invalid SIM PIN request")?;
    if !valid_pin(pin) {
        return Ok(json!({"error":"invalid_pin"}));
    }
    let Some(t) = t else {
        return Ok(json!({"error":"sim_unavailable"}));
    };
    match action {
        "U" if t.pin_required() && t.retries.is_some_and(|r| r != 0) => {
            if send_pin(&conn, &t, pin).await.is_ok() {
                Ok(json!({"ok":true}))
            } else {
                Ok(json!({"error":"unlock_unconfirmed"}))
            }
        }
        "A" if t.unlocked() => {
            let Some(card) = t.iccid else {
                return Ok(json!({"error":"sim_identity_unavailable"}));
            };
            save(
                profile,
                &Saved {
                    card,
                    pin,
                    pending: false,
                    boot: "",
                },
            )?;
            Ok(json!({"ok":true}))
        }
        "U" | "A" => Ok(json!({"error":"sim_state_changed"})),
        _ => Err("invalid SIM PIN command".into()),
    }
}

async fn connection(stream: tokio::net::UnixStream, profile: &Path, uid: u32) -> Result<()> {
    if stream.peer_cred()?.uid() != uid {
        return Err("unauthorized peer".into());
    }
    let (input, mut output) = stream.into_split();
    let mut line = Zeroizing::new(Vec::with_capacity(24));
    let mut input = input.take(24);
    while let Ok(byte) = input.read_u8().await {
        line.push(byte);
        if byte == b'\n' {
            break;
        }
    }
    let text = std::str::from_utf8(&line)?
        .strip_suffix('\n')
        .ok_or("incomplete SIM PIN request")?;
    let response = command(text, profile)
        .await
        .unwrap_or_else(|_| json!({"error":"sim_pin_unavailable"}));
    output.write_all(&serde_json::to_vec(&response)?).await?;
    Ok(())
}

pub(crate) fn root() -> Result<()> {
    if !rustix::process::geteuid().is_root() {
        return Err("SIM PIN broker requires root".into());
    }
    let uid = core_uid()?;
    let parent = Path::new(SAVED);
    match std::fs::DirBuilder::new().mode(0o700).create(parent) {
        Ok(()) => {
            std::fs::File::open(parent.parent().ok_or("invalid state directory")?)?.sync_all()?
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    let _lock = rustsimhub_auth::lock_private_directory(parent)?;
    let profile = PathBuf::from(parent).join("profile.json");
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let boot = boot.trim();
    if boot.len() != 36 {
        return Err("invalid boot identity".into());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let addr = SocketAddr::from_abstract_name(SOCKET)?;
        let listener = std::os::unix::net::UnixListener::bind_addr(&addr)?;
        listener.set_nonblocking(true)?;
        let listener = tokio::net::UnixListener::from_std(listener)?;
        let mut tick = tokio::time::interval(Duration::from_secs(12));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (stream, _) = accepted?;
                    let _ = tokio::time::timeout(Duration::from_secs(11), connection(stream, &profile, uid)).await;
                }
                _ = tick.tick() => {
                    let _ = tokio::time::timeout(Duration::from_secs(8), auto_unlock(&profile, boot)).await;
                }
            }
        }
    })
}

pub(crate) fn dispatch(
    auth: &std::sync::Mutex<rustsimhub_auth::Auth>,
    cmd: rustsimhub_wire::AuthCommand,
) -> rustsimhub_auth::Result<Value> {
    use rustsimhub_auth::Error;
    use rustsimhub_wire::AuthCommand::*;
    let (token, command, pin) = match cmd {
        SimPinStatus { token } => (token, 'S', None),
        UnlockSimPin { token, pin } => (token, 'U', Some(Zeroizing::new(pin))),
        SetSimPinAuto { token, pin } => {
            let command = if pin.is_some() { 'A' } else { 'D' };
            (token, command, pin.map(Zeroizing::new))
        }
        _ => return Err(Error::InvalidInput),
    };
    auth.try_lock()
        .map_err(|_| Error::Busy)?
        .owner_session(&token)?;
    let mut request = Zeroizing::new(Vec::with_capacity(16));
    request.push(command as u8);
    if let Some(pin) = pin {
        if !valid_pin(&pin) {
            return Err(Error::InvalidInput);
        }
        request.push(b' ');
        request.extend_from_slice(pin.as_bytes());
    }
    request.push(b'\n');
    crate::bluetooth_mode::request_on(SOCKET, &request, Duration::from_secs(12))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_needs_same_card_an_unused_boot_and_at_least_three_tries() {
        let mut target = Target {
            owner: ":1.10".into(),
            sim: "/org/freedesktop/ModemManager1/SIM/0".try_into().unwrap(),
            iccid: Some([5; 32]),
            lock: PIN,
            state: LOCKED,
            retries: Some(3),
        };
        let mut saved = Saved {
            card: [5; 32],
            pin: "1111",
            pending: false,
            boot: "previous",
        };
        assert!(auto_ready(&target, &saved, "current"));
        assert!(!auto_ready(&target, &saved, "previous"));
        saved.pending = true;
        assert!(!auto_ready(&target, &saved, "current"));
        saved.pending = false;
        for tries in [None, Some(0), Some(1), Some(2)] {
            target.retries = tries;
            assert!(!auto_ready(&target, &saved, "current"));
        }
        target.retries = Some(3);
        for id in [None, Some([4; 32])] {
            target.iccid = id;
            assert!(!auto_ready(&target, &saved, "current"));
        }
        target.iccid = Some([5; 32]);
        target.lock = PUK;
        assert!(!auto_ready(&target, &saved, "current"));
    }

    #[test]
    fn pending_attempt_survives_reopening_and_profile_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let profile = dir.path().join("profile.json");
        assert!(read_saved(&profile).unwrap().is_none());
        let mut saved = Saved {
            card: [5; 32],
            pin: "1111",
            pending: true,
            boot: "first",
        };
        save(&profile, &saved).unwrap();
        let from_disk = read_saved(&profile).unwrap().unwrap();
        let attempt: Saved<'_> = serde_json::from_slice(&from_disk).unwrap();
        assert!(attempt.pending);
        assert_eq!(attempt.boot, "first");
        assert_eq!(
            profile.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        saved.pending = false;
        save(&profile, &saved).unwrap();
        let from_disk = read_saved(&profile).unwrap().unwrap();
        assert!(
            !serde_json::from_slice::<Saved<'_>>(&from_disk)
                .unwrap()
                .pending
        );
    }
}
