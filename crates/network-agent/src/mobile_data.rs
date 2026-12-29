// SPDX-License-Identifier: AGPL-3.0-only
//! One-shot changes to an explicitly configured NetworkManager data profile.
use crate::linux::{checked, command, publish, uptime_ms, Result, BASE, INPUT};
use rustsimhub_network_agent::interface_valid;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    path::Path,
    time::{Duration, Instant},
};

const NM: &str = "/usr/bin/nmcli";
const INPUT_NAME: &str = "mobile-data.json";
const JOURNAL: &str = "mobile-data-receipts.json";
const MAX_REQUESTS: usize = 512;
pub(crate) const MAX_SAVED_GSM: usize = 8;
const MAX_TTL_MS: u64 = 15_000;
const UNICOM_APN: &str = "3gnet";
const TELECOM_APN: &str = "ctnet";
pub(crate) const TEMP_PROFILE_NAME: &str = "RustSimHub ordinary mobile data";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    request_id: String,
    boot_id: String,
    expires_uptime_ms: u64,
    version: String,
    enabled: bool,
}

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Request {
    fn fresh(&self, boot: &str, now: u64) -> bool {
        uuid(&self.request_id)
            && digest(&self.version)
            && self.boot_id == boot
            && (1..=MAX_TTL_MS).contains(&self.expires_uptime_ms.saturating_sub(now))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Applied,
    Rejected,
    Unknown,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    boot_id: String,
    seen: Vec<String>,
    outcome: Option<Outcome>,
}

impl Ledger {
    fn new(boot: &str) -> Self {
        Self {
            boot_id: boot.to_owned(),
            seen: Vec::new(),
            outcome: None,
        }
    }

    fn load(dir: &Path, uid: u32, boot: &str) -> Result<Self> {
        let path = dir.join(JOURNAL);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::new(boot));
            }
            other => {
                other?;
            }
        }
        let saved: Self = serde_json::from_slice(&checked(&path, uid, 0o600)?)?;
        let unique: HashSet<_> = saved.seen.iter().collect();
        if !uuid(&saved.boot_id)
            || saved.seen.len() > MAX_REQUESTS
            || unique.len() != saved.seen.len()
            || !saved.seen.iter().all(|id| uuid(id))
            || saved.seen.is_empty() == saved.outcome.is_some()
        {
            return Err("invalid mobile data journal".into());
        }
        Ok(if saved.boot_id == boot {
            saved
        } else {
            Self::new(boot)
        })
    }

    fn remember(&self, id: &str, outcome: Outcome) -> Self {
        let mut next = self.clone();
        next.seen.push(id.to_owned());
        next.outcome = Some(outcome);
        next
    }
}

#[derive(PartialEq, Eq)]
struct Profile {
    uuid: String,
    apn: String,
    device: String,
    bound_device: String,
    sim_operator: String,
    home_only: bool,
    enabled: bool,
}

impl Profile {
    fn same_settings(&self, other: &Self) -> bool {
        self.uuid == other.uuid
            && self.apn == other.apn
            && self.device == other.device
            && self.bound_device == other.bound_device
            && self.sim_operator == other.sim_operator
            && self.home_only == other.home_only
    }

    fn version(&self, sim: &str, journal: &Ledger) -> String {
        let observation = serde_json::to_vec(&(
            "RustSimHub.MobileData.v1",
            &journal.boot_id,
            journal.seen.last(),
            sim,
            &self.uuid,
            &self.apn,
            &self.device,
            &self.bound_device,
            &self.sim_operator,
            self.home_only,
            self.enabled,
        ))
        .expect("serialization of scalar mobile-data metadata");
        format!("{:x}", Sha256::digest(observation))
    }
}

pub(crate) fn special_apn(apn: &str) -> bool {
    apn.split(['.', '-']).any(|part| {
        matches!(
            part.to_ascii_lowercase().as_str(),
            "ims"
                | "sos"
                | "emergency"
                | "xcap"
                | "volte"
                | "vowifi"
                | "voice"
                | "mms"
                | "supl"
                | "ia"
                | "mcx"
                | "cbs"
                | "fota"
        )
    })
}

fn blank(value: &str) -> bool {
    value.is_empty() || value == "--"
}

pub(crate) fn default_apn(operator: &str) -> Option<&'static str> {
    match operator {
        "46001" | "46006" | "46009" => Some(UNICOM_APN),
        "46011" => Some(TELECOM_APN),
        _ => None,
    }
}

type Nm<'a> = dyn FnMut(&[&str]) -> Result<String> + 'a;

fn live_device(
    nm: &mut Nm<'_>,
    enabled: bool,
    connected: &str,
    id: &str,
) -> Result<Option<String>> {
    let devices = nm(&[
        "-t",
        "--escape",
        "no",
        "-f",
        "DEVICE,TYPE",
        "device",
        "status",
    ])?;
    let mut gsm = devices.lines().filter_map(|row| row.strip_suffix(":gsm"));
    let Some(device) = gsm.next().filter(|name| interface_valid(name)) else {
        return Ok(None);
    };
    if gsm.next().is_some() || enabled && connected != device {
        return Ok(None);
    }
    let state = nm(&[
        "-g",
        "GENERAL.STATE,GENERAL.CON-UUID",
        "device",
        "show",
        device,
    ])?;
    let mut fields = state.lines();
    let number = fields
        .next()
        .and_then(|line| line.split_whitespace().next());
    let active_id = fields.next().unwrap_or("");
    if fields.next().is_some()
        || !(enabled && number == Some("100") && active_id == id
            || !enabled && number == Some("30") && blank(active_id))
    {
        return Ok(None);
    }
    Ok(Some(device.to_owned()))
}

fn eligible_profile(
    nm: &mut Nm<'_>,
    fallback_operator: Option<&str>,
    idle_gsm: Option<&str>,
) -> Result<Option<Profile>> {
    let catalogue = nm(&[
        "-t",
        "--escape",
        "no",
        "-f",
        "UUID,TYPE,ACTIVE,DEVICE",
        "connection",
        "show",
    ])?;
    let mut candidate = None;
    let mut gsm_count = 0;
    for row in catalogue.lines() {
        let mut fields = row.split(':');
        let id = fields.next().ok_or("missing network profile")?;
        if fields.next() != Some("gsm") {
            continue;
        }
        gsm_count += 1;
        if gsm_count > MAX_SAVED_GSM || !uuid(id) {
            return Ok(None);
        }
        let active = match fields.next() {
            Some("yes") => true,
            Some("no") => false,
            _ => return Ok(None),
        };
        let connected = fields.next().unwrap_or("");
        if fields.next().is_some() || !active && !blank(connected) {
            return Ok(None);
        }
        let details = nm(&[
            "-g",
            "gsm.apn,gsm.auto-config,connection.autoconnect,gsm.home-only,gsm.initial-eps-bearer-configure,gsm.network-id,gsm.sim-operator-id,connection.interface-name",
            "connection",
            "show",
            "uuid",
            id,
        ])?;
        let mut values = details.lines();
        let apn = values.next().unwrap_or("");
        if special_apn(apn) {
            // Never replace another NM bearer on the modem.
            if active {
                return Ok(None);
            }
            continue;
        }
        if candidate.is_some()
            || blank(apn)
            || apn.len() > 100
            || !apn
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
            || values.next() != Some("no")
            || values.next() != Some("no")
        {
            return Ok(None);
        }
        let home_only = match values.next() {
            Some("yes") => true,
            Some("no") => false,
            _ => return Ok(None),
        };
        if values.next() != Some("no") || !values.next().is_some_and(blank) {
            return Ok(None);
        }
        let sim_operator = values.next().filter(|value| !blank(value)).unwrap_or("");
        if !sim_operator.is_empty()
            && (!matches!(sim_operator.len(), 5 | 6)
                || !sim_operator.bytes().all(|b| b.is_ascii_digit()))
        {
            return Ok(None);
        }
        let bound = values.next().filter(|value| !blank(value)).unwrap_or("");
        if values.next().is_some() {
            return Ok(None);
        }
        candidate = Some((
            id,
            apn.to_owned(),
            connected,
            bound.to_owned(),
            sim_operator.to_owned(),
            home_only,
            active,
        ));
    }
    let (id, apn, connected, bound_device, sim_operator, home_only, enabled) = match candidate {
        Some(profile) => profile,
        None if gsm_count == 0 => {
            let Some((operator, apn)) =
                fallback_operator.and_then(|code| default_apn(code).map(|apn| (code, apn)))
            else {
                return Ok(None);
            };
            (
                "",
                apn.to_owned(),
                "",
                String::new(),
                operator.to_owned(),
                true,
                false,
            )
        }
        None => return Ok(None),
    };
    let device = match idle_gsm {
        Some(name) if !enabled => name.to_owned(),
        _ => {
            let Some(name) = live_device(nm, enabled, connected, id)? else {
                return Ok(None);
            };
            name
        }
    };
    if !bound_device.is_empty() && bound_device != device {
        return Ok(None);
    }
    Ok(Some(Profile {
        uuid: id.to_owned(),
        apn,
        device: device.clone(),
        bound_device: if id.is_empty() { device } else { bound_device },
        sim_operator,
        home_only,
        enabled,
    }))
}

pub(crate) struct Radio {
    pub sim: String,
    pub home: bool,
    pub operator: Option<String>,
    pub data_interface: Option<String>,
}

pub(crate) struct Guard<'a> {
    pub quota_enabled: bool,
    pub blocked: bool,
    pub measured_interfaces: &'a [String],
    pub idle_gsm: Option<&'a str>,
}

impl Guard<'_> {
    fn permits(&self, radio: &Radio) -> bool {
        radio.home
            && !self.blocked
            && (!self.quota_enabled
                || radio
                    .data_interface
                    .as_ref()
                    .is_some_and(|iface| self.measured_interfaces.contains(iface)))
    }
}

impl Radio {
    fn fallback_operator(&self) -> Option<&str> {
        self.home
            .then_some(self.operator.as_deref())
            .flatten()
            .filter(|operator| default_apn(operator).is_some())
    }

    fn allows_profile(&self, profile: &Profile) -> bool {
        profile.sim_operator.is_empty() || self.operator.as_deref() == Some(&profile.sim_operator)
    }
}

struct Io<'a> {
    nm: &'a mut Nm<'a>,
    radio: &'a mut dyn FnMut() -> Result<Radio>,
    clock: &'a dyn Fn() -> Result<u64>,
    save: &'a mut dyn FnMut(&Ledger) -> Result<()>,
}

pub(crate) struct Monitor {
    ledger: Option<Ledger>,
    updated: Option<Instant>,
    observed_sim: String,
    observed_fallback: Option<String>,
    observed_idle: Option<String>,
    status: Value,
    home_only_active: Option<String>,
}

impl Monitor {
    /// The connected ordinary-data profile, if it may only be used at home.
    pub(crate) fn home_only_active(&self) -> Option<&str> {
        self.home_only_active.as_deref()
    }

    pub(crate) fn new(boot: &str) -> Self {
        Self::with_ledger(Ledger::load(Path::new(BASE), 0, boot).ok())
    }

    fn with_ledger(ledger: Option<Ledger>) -> Self {
        Self {
            ledger,
            updated: None,
            observed_sim: String::new(),
            observed_fallback: None,
            observed_idle: None,
            status: json!({"available":false}),
            home_only_active: None,
        }
    }

    pub(crate) fn pending(&self, boot: &str) -> Option<Request> {
        let ledger = self.ledger.as_ref()?;
        let file = Path::new(INPUT).join(INPUT_NAME);
        let request: Request = serde_json::from_slice(&checked(&file, 986, 0o640).ok()?).ok()?;
        (ledger.seen.len() < MAX_REQUESTS
            && !ledger.seen.contains(&request.request_id)
            && request.fresh(boot, uptime_ms().ok()?))
        .then_some(request)
    }

    pub(crate) fn tick(
        &mut self,
        sim: &str,
        fallback_operator: Option<&str>,
        request: Option<Request>,
        guard: Guard<'_>,
        fresh_radio: impl FnMut() -> Result<Radio>,
    ) -> Value {
        self.sample(
            sim,
            fallback_operator,
            request,
            guard,
            &mut Io {
                nm: &mut |args| command(NM, args, None),
                radio: &mut { fresh_radio },
                clock: &uptime_ms,
                save: &mut |ledger| publish(BASE, JOURNAL, ledger, 0o600),
            },
        )
    }

    fn sample(
        &mut self,
        sim: &str,
        fallback_operator: Option<&str>,
        request: Option<Request>,
        guard: Guard<'_>,
        io: &mut Io<'_>,
    ) -> Value {
        if request.is_none()
            && self.observed_sim == sim
            && self.observed_idle.as_deref() == guard.idle_gsm
            && self.observed_fallback.as_deref() == fallback_operator
            && self
                .updated
                .is_some_and(|at| at.elapsed() < Duration::from_secs(10))
        {
            return self.status.clone();
        }
        self.updated = Some(Instant::now());
        self.observed_sim = sim.to_owned();
        self.observed_idle = guard.idle_gsm.map(str::to_owned);
        self.observed_fallback = fallback_operator.map(str::to_owned);
        self.status = self.update(sim, fallback_operator, request, guard, io);
        self.status.clone()
    }

    fn update(
        &mut self,
        sim: &str,
        fallback_operator: Option<&str>,
        request: Option<Request>,
        guard: Guard<'_>,
        io: &mut Io<'_>,
    ) -> Value {
        self.home_only_active = None;
        let Some(ledger) = self.ledger.as_mut() else {
            return json!({"available":false,"reason":"普通数据操作记录不可用"});
        };
        let available_sim = digest(sim);
        // A request always re-reads NetworkManager, including preflight and readback.
        let idle = if request.is_none() {
            guard.idle_gsm
        } else {
            None
        };
        let mut current = available_sim
            .then(|| {
                eligible_profile(io.nm, fallback_operator, idle)
                    .ok()
                    .flatten()
            })
            .flatten();
        if let Some(request) = request.filter(|r| {
            ledger.seen.len() < MAX_REQUESTS
                && !ledger.seen.contains(&r.request_id)
                && (io.clock)().is_ok_and(|now| r.fresh(&ledger.boot_id, now))
        }) {
            let target = current
                .as_ref()
                .filter(|p| p.version(sim, ledger) == request.version);
            let mut receipt = ledger.remember(&request.request_id, Outcome::Rejected);
            if target.is_some() {
                receipt.outcome = Some(Outcome::Unknown);
            }
            // The input file is read-only. Record consumption durably before
            // issuing a command, even when the previous agent stopped mid-call.
            if (io.save)(&receipt).is_err() {
                return json!({"available":false,"reason":"无法保存普通数据操作记录"});
            }
            *ledger = receipt.clone();
            if let Some(target) = target {
                let (outcome, after) = change(target, sim, &request, &guard, io);
                current = after;
                receipt.outcome = Some(outcome);
                if (io.save)(&receipt).is_ok() {
                    *ledger = receipt;
                }
            }
        }
        self.home_only_active = current
            .as_ref()
            .filter(|profile| profile.enabled && profile.home_only)
            .map(|profile| profile.uuid.clone());
        status(current.as_ref(), sim, ledger)
    }
}

fn change(
    target: &Profile,
    sim: &str,
    request: &Request,
    guard: &Guard<'_>,
    io: &mut Io<'_>,
) -> (Outcome, Option<Profile>) {
    let Ok(radio) = (io.radio)() else {
        return (Outcome::Rejected, None);
    };
    if radio.sim != sim {
        return (Outcome::Rejected, None);
    }
    let current = eligible_profile(io.nm, radio.fallback_operator(), None)
        .ok()
        .flatten();
    let Some(next) = current.as_ref() else {
        return (Outcome::Rejected, None);
    };
    if next != target
        || !(io.clock)().is_ok_and(|now| request.fresh(&request.boot_id, now))
        || request.enabled
            && !next.enabled
            && !(guard.permits(&radio) && radio.allows_profile(next))
    {
        return (Outcome::Rejected, current);
    }
    if next.enabled == request.enabled {
        return (Outcome::Applied, current);
    }
    let created;
    let target = if target.uuid.is_empty() {
        // This is the unique disconnected device with no saved GSM profiles.
        // A temporary settings record cannot activate itself or survive NM.
        if create_profile(io.nm, target, &request.request_id).is_err() {
            return (Outcome::Unknown, None);
        }
        created = eligible_profile(io.nm, None, None).ok().flatten();
        let Some(profile) = created.as_ref().filter(|profile| {
            profile.uuid == request.request_id
                && !profile.enabled
                && profile.apn == target.apn
                && profile.device == target.device
                && profile.bound_device == target.bound_device
                && profile.home_only
                && profile.sim_operator == target.sim_operator
        }) else {
            return (Outcome::Unknown, None);
        };
        if !(io.radio)().is_ok_and(|radio| {
            radio.sim == sim && guard.permits(&radio) && radio.allows_profile(profile)
        }) || !(io.clock)().is_ok_and(|now| request.fresh(&request.boot_id, now))
        {
            return (Outcome::Rejected, None);
        }
        profile
    } else {
        target
    };
    let mut args = vec![
        "-w",
        "3",
        "connection",
        if request.enabled { "up" } else { "down" },
        "uuid",
        &target.uuid,
    ];
    if request.enabled {
        args.extend(["ifname", &target.device]);
    }
    // Exactly one UUID-bound NM request. Even if the tool times out, only
    // report an observed outcome. Do not retry, roll back, or touch the radio.
    let _ = (io.nm)(&args);
    let after = eligible_profile(io.nm, None, None)
        .ok()
        .flatten()
        .filter(|profile| {
            target.same_settings(profile) && (io.radio)().is_ok_and(|radio| radio.sim == sim)
        });
    let outcome = if after
        .as_ref()
        .is_some_and(|profile| profile.enabled == request.enabled)
    {
        Outcome::Applied
    } else {
        Outcome::Unknown
    };
    (outcome, after)
}

fn create_profile(nm: &mut Nm<'_>, target: &Profile, id: &str) -> Result<()> {
    nm(&[
        "-w",
        "3",
        "connection",
        "add",
        "save",
        "no",
        "type",
        "gsm",
        "con-name",
        TEMP_PROFILE_NAME,
        "ifname",
        &target.device,
        "connection.uuid",
        id,
        "connection.autoconnect",
        "no",
        "gsm.auto-config",
        "no",
        "gsm.apn",
        &target.apn,
        "gsm.home-only",
        "yes",
        "gsm.initial-eps-bearer-configure",
        "no",
        "gsm.sim-operator-id",
        &target.sim_operator,
        "ipv4.route-metric",
        "700",
        "ipv6.route-metric",
        "700",
    ])?;
    Ok(())
}

fn status(current: Option<&Profile>, sim: &str, ledger: &Ledger) -> Value {
    let mut status = if ledger.seen.len() == MAX_REQUESTS {
        json!({"available":false,"reason":"本次开机的普通数据操作记录已满"})
    } else {
        match current {
            Some(profile) => {
                json!({"available":true,"enabled":profile.enabled,"version":profile.version(sim,ledger)})
            }
            None => json!({"available":false,"reason":if sim.is_empty() {
                "SIM 状态暂不可用"
            } else {
                "需要唯一、停用自动连接且能确认状态的普通蜂窝数据配置"
            }}),
        }
    };
    if let (Some(id), Some(outcome)) = (ledger.seen.last(), ledger.outcome) {
        status["request_id"] = json!(id);
        status["state"] = json!(outcome);
    }
    status
}

#[cfg(test)]
#[path = "mobile_data_tests.rs"]
mod tests;
