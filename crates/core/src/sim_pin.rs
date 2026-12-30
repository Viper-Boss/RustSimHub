// SPDX-License-Identifier: AGPL-3.0-only
//! The root broker grants the Core UID fixed PIN1 and basic ADN record operations.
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
mod directory;
pub(crate) use directory::directory;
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
    puk_retries: Option<u32>,
    protection: Option<bool>,
}

impl Target {
    fn pin_required(&self) -> bool {
        self.lock == PIN && self.state == LOCKED
    }
    /// Registration comes and goes while the owner types. Only a different card,
    /// lock, count or modem service makes an earlier view out of date.
    fn same_view(&self, other: &Self) -> bool {
        let class = |t: &Self| (t.pin_required(), t.unlocked(), t.state == LOCKED);
        class(self) == class(other)
            && Self {
                state: other.state,
                ..self.clone()
            } == *other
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
    let mut modems = objects.values().filter(|v| v.contains_key(MODEM));
    let Some(interfaces) = modems.next() else {
        return Ok(None);
    };
    if modems.next().is_some() {
        return Err("ambiguous modem".into());
    }
    let p = interfaces.get(MODEM).ok_or("missing modem")?;
    let protection = interfaces
        .get("org.freedesktop.ModemManager1.Modem.Modem3gpp")
        .and_then(|v| v.get("EnabledFacilityLocks"))
        .and_then(|v| u32::try_from(v).ok())
        .map(|n| n & 1 != 0);
    let property = |name| p.get(name).ok_or("missing modem property");
    let sim = OwnedObjectPath::try_from(property("Sim")?.try_clone()?)?;
    if sim.as_str() == "/" {
        return Ok(None);
    }
    let lock = u32::try_from(property("UnlockRequired")?)?;
    let state = i32::try_from(property("State")?)?;
    let counts = p
        .get("UnlockRetries")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v: OwnedValue| HashMap::<u32, u32>::try_from(v).ok());
    let puk_retries = counts
        .as_ref()
        .and_then(|v| v.get(&PUK).copied())
        .filter(|v| *v <= 10);
    let retries = counts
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
        puk_retries,
        protection,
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
    let saved: Saved<'_> = serde_json::from_slice(&raw)?;
    if saved.pending || saved.boot == boot {
        return Ok(());
    }
    let conn = zbus::Connection::system().await?;
    auto_unlock_on(&conn, profile, boot, saved).await
}

async fn auto_unlock_on<'a>(
    conn: &zbus::Connection,
    profile: &Path,
    boot: &'a str,
    mut saved: Saved<'a>,
) -> Result<()> {
    let Some(target) = target(conn).await? else {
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
    send_pin(conn, &target, saved.pin).await?;
    saved.pending = false;
    save(profile, &saved)?;
    Ok(())
}

// The broker serializes requests. A write consumes all outstanding views, including
// those from other tabs, before any hardware operation (even if it times out).
#[derive(Default)]
struct Tickets(std::collections::VecDeque<(String, Option<Target>, std::time::Instant)>);
impl Tickets {
    fn issue(&mut self, t: &Option<Target>) -> Result<String> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|_| "ticket unavailable")?;
        let id = format!("{:032x}", u128::from_le_bytes(bytes));
        if self.0.len() >= 16 {
            self.0.pop_front();
        }
        self.0
            .push_back((id.clone(), t.clone(), std::time::Instant::now()));
        Ok(id)
    }
    fn consume(&mut self, id: &str, t: &Option<Target>) -> bool {
        let valid = self.0.iter().any(|(key, expected, at)| {
            let same = match (t, expected) {
                (Some(t), Some(expected)) => t.same_view(expected),
                (None, None) => true,
                _ => false,
            };
            key == id && same && at.elapsed() < Duration::from_secs(300)
        });
        if valid {
            self.0.clear();
        }
        valid
    }
}

fn allowed(t: &Target, action: &str, code: &str, new_pin: &str) -> bool {
    if !valid_pin(code) {
        return false;
    }
    if action == "P" {
        return code.len() == 8
            && valid_pin(new_pin)
            && t.lock == PUK
            && t.state == LOCKED
            && t.puk_retries.is_some_and(|r| r > 0);
    }
    if action == "A" {
        return new_pin.is_empty()
            && t.unlocked()
            && t.protection == Some(true)
            && t.iccid.is_some();
    }
    if !t.retries.is_some_and(|r| r > 0) {
        return false;
    }
    match action {
        "U" => t.pin_required() && new_pin.is_empty(),
        "E" | "F" => t.unlocked() && t.protection == Some(action == "F") && new_pin.is_empty(),
        "C" => t.unlocked() && t.protection == Some(true) && valid_pin(new_pin) && new_pin != code,
        _ => false,
    }
}
fn forget(profile: &Path) -> Result<()> {
    match std::fs::remove_file(profile) {
        Ok(()) => {
            std::fs::File::open(profile.parent().ok_or("invalid SIM PIN directory")?)?.sync_all()?
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

async fn command(line: &str, profile: &Path, tickets: &mut Tickets) -> Result<Value> {
    let conn = zbus::Connection::system().await?;
    command_on(&conn, line, profile, tickets).await
}

async fn command_on(
    conn: &zbus::Connection,
    line: &str,
    profile: &Path,
    tickets: &mut Tickets,
) -> Result<Value> {
    let t = target(conn).await?;
    if let Some(payload) = line.strip_prefix("SMS:") {
        return directory::execute_slots(t, payload).await;
    }
    if let Some(payload) = line.strip_prefix("ADN:") {
        return directory::execute(t, payload).await;
    }
    if line == "S" {
        // A damaged record must not hide the lock state or block unlocking. It is
        // never used, and the page offers to clear it.
        let raw = read_saved(profile);
        let saved: Result<Option<Saved<'_>>> = match &raw {
            Ok(Some(raw)) => serde_json::from_slice(raw).map(Some).map_err(Into::into),
            Ok(None) => Ok(None),
            Err(_) => Err("unreadable SIM PIN state".into()),
        };
        let auto = match (saved.as_ref().unwrap_or(&None), &t) {
            _ if saved.is_err() => "damaged",
            (None, _) => "off",
            (Some(s), Some(t)) if t.iccid == Some(s.card) && s.pending => "paused",
            (Some(s), Some(t)) if t.iccid == Some(s.card) => "on",
            _ => "other_sim",
        };
        let state = match &t {
            Some(t) if t.pin_required() => "pin",
            Some(t) if t.lock == PUK && t.state == LOCKED => "puk",
            Some(t) if t.unlocked() => "unlocked",
            Some(_) => "unavailable",
            None => "absent",
        };
        let ticket = tickets.issue(&t)?;
        return Ok(
            json!({"state":state,"ticket":ticket,"retries":t.as_ref().and_then(|t|t.retries),
            "puk_retries":t.as_ref().and_then(|t|t.puk_retries),
            "protection":t.as_ref().filter(|t|t.unlocked()).and_then(|t|t.protection),
            "can_save":t.as_ref().is_some_and(|t|t.unlocked()&&t.iccid.is_some()&&t.protection==Some(true)), "auto":auto}),
        );
    }
    let mut fields = line.split(' ');
    let action = fields.next().unwrap_or_default();
    let ticket = fields.next().unwrap_or_default();
    if !tickets.consume(ticket, &t) {
        return Ok(json!({"error":"sim_state_changed"}));
    }
    if action == "D" && fields.next().is_none() {
        forget(profile)?;
        return Ok(json!({"ok":true}));
    }
    let Some(t) = t else {
        return Ok(json!({"error":"sim_unavailable"}));
    };
    let code = fields.next().unwrap_or_default();
    let new_pin = fields.next().unwrap_or_default();
    if fields.next().is_some() || !allowed(&t, action, code, new_pin) {
        return Ok(json!({"error":"sim_state_changed"}));
    }
    if action == "A" {
        save(
            profile,
            &Saved {
                card: t.iccid.ok_or("missing card")?,
                pin: code,
                pending: false,
                boot: "",
            },
        )?;
        return Ok(json!({"ok":true}));
    }
    // A lost reply cannot leave the old saved PIN armed after a credential change.
    if matches!(action, "C" | "P" | "F" | "E") {
        let other_card = read_saved(profile).ok().flatten().is_some_and(|raw| {
            serde_json::from_slice::<Saved<'_>>(&raw)
                .is_ok_and(|saved| t.iccid.is_some() && t.iccid != Some(saved.card))
        });
        // An unreadable record cannot be shown to belong to another card.
        if !other_card {
            forget(profile)?;
        }
    }
    if !target(conn).await?.is_some_and(|now| now.same_view(&t)) {
        return Ok(json!({"error":"sim_state_changed"}));
    }
    let object = zbus::Proxy::new(conn, t.owner.as_str(), t.sim.as_str(), SIM).await?;
    let result = match action {
        "U" => object.call::<_, _, ()>("SendPin", &(code,)).await,
        "P" => object.call::<_, _, ()>("SendPuk", &(code, new_pin)).await,
        "C" => object.call::<_, _, ()>("ChangePin", &(code, new_pin)).await,
        "E" | "F" => {
            object
                .call::<_, _, ()>("EnablePin", &(code, action == "E"))
                .await
        }
        _ => return Err("invalid operation".into()),
    };
    Ok(match result {
        Ok(()) => json!({"ok":true}),
        // ModemManager names a code the card itself refused. Anything else, such
        // as a timeout or a lost service, leaves the outcome unknown.
        Err(zbus::Error::MethodError(name, ..))
            if matches!(
                name.as_str().rsplit('.').next(),
                Some("IncorrectPassword" | "SimPuk")
            ) =>
        {
            json!({"error":"code_refused"})
        }
        Err(_) => json!({"error":"unlock_unconfirmed"}),
    })
}

async fn connection(
    stream: tokio::net::UnixStream,
    profile: &Path,
    uid: u32,
    tickets: &mut Tickets,
) -> Result<()> {
    if stream.peer_cred()?.uid() != uid {
        return Err("unauthorized peer".into());
    }
    let (input, mut output) = stream.into_split();
    let mut line = Zeroizing::new(Vec::with_capacity(64));
    let mut input = input.take(1024);
    while let Ok(byte) = input.read_u8().await {
        line.push(byte);
        if byte == b'\n' {
            break;
        }
    }
    let text = std::str::from_utf8(&line)?
        .strip_suffix('\n')
        .ok_or("incomplete SIM PIN request")?;
    if text.len() >= 64 && !text.starts_with("ADN:") && !text.starts_with("SMS:") {
        return Err("oversize".into());
    }
    let response = command(text, profile, tickets)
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
        let mut tickets=Tickets::default();
        let mut tick = tokio::time::interval(Duration::from_secs(12));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (stream, _) = accepted?;
                    let _ = tokio::time::timeout(Duration::from_secs(11), connection(stream,&profile,uid,&mut tickets)).await;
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
    let (token, command, ticket, first, second) = match cmd {
        SimPinStatus { token } => (token, 'S', None, None, None),
        UnlockSimPin { token, ticket, pin } => (token, 'U', Some(ticket), Some(pin), None),
        SetSimPinAuto { token, ticket, pin } => (
            token,
            if pin.is_some() { 'A' } else { 'D' },
            Some(ticket),
            pin,
            None,
        ),
        UnblockSimPin {
            token,
            ticket,
            puk,
            new_pin,
        } => (token, 'P', Some(ticket), Some(puk), Some(new_pin)),
        ChangeSimPin {
            token,
            ticket,
            pin,
            new_pin,
        } => (token, 'C', Some(ticket), Some(pin), Some(new_pin)),
        SetSimPinProtection {
            token,
            ticket,
            pin,
            enabled,
        } => (
            token,
            if enabled { 'E' } else { 'F' },
            Some(ticket),
            Some(pin),
            None,
        ),
        _ => return Err(Error::InvalidInput),
    };
    let codes = [first.map(Zeroizing::new), second.map(Zeroizing::new)];
    auth.try_lock()
        .map_err(|_| Error::Busy)?
        .owner_session(&token)?;
    let mut request = Zeroizing::new(Vec::with_capacity(64));
    request.push(command as u8);
    if let Some(ticket) = ticket {
        if ticket.len() != 32 || !ticket.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::InvalidInput);
        }
        request.push(b' ');
        request.extend_from_slice(ticket.as_bytes());
    }
    for pin in codes.iter().flatten() {
        if !valid_pin(pin) {
            return Err(Error::InvalidInput);
        }
        request.push(b' ');
        request.extend_from_slice(pin.as_bytes());
    }
    request.push(b'\n');
    crate::bluetooth_mode::request_on(SOCKET, &request, Duration::from_secs(12))
}

#[cfg(test)]
#[path = "sim_pin_card_tests.rs"]
mod card_tests;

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
            puk_retries: Some(10),
            protection: Some(true),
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
    fn manual_actions_require_fresh_card_state_and_correct_code_shape() {
        let mut t = Target {
            owner: ":1.42".into(),
            sim: "/SIM/0".try_into().unwrap(),
            iccid: Some([1; 32]),
            lock: 3,
            state: 8,
            retries: Some(3),
            puk_retries: Some(10),
            protection: Some(false),
        };
        let mut tickets = Tickets::default();
        let ticket = tickets.issue(&Some(t.clone())).unwrap();
        t.iccid = Some([2; 32]);
        assert!(!tickets.consume(&ticket, &Some(t.clone())));
        let ticket = tickets.issue(&Some(t.clone())).unwrap();
        assert!(tickets.consume(&ticket, &Some(t.clone())));
        assert!(!tickets.consume(&ticket, &Some(t.clone())));
        assert!(allowed(&t, "E", "0123", ""));
        assert!(!allowed(&t, "A", "0123", ""));
        t.protection = Some(true);
        assert!(allowed(&t, "F", "0123", ""));
        assert!(allowed(&t, "C", "0123", "1234"));
        assert!(!allowed(&t, "C", "0123", "0123"));
        assert!(!allowed(&t, "U", "0123", ""));
        t.state = LOCKED;
        t.lock = PUK;
        assert!(allowed(&t, "P", "00123456", "1234"));
        assert!(!allowed(&t, "P", "1234", "1234"));
        assert!(!allowed(&t, "P", "12345678", "123x"));
        t.puk_retries = Some(0);
        assert!(!allowed(&t, "P", "12345678", "1234"));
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
