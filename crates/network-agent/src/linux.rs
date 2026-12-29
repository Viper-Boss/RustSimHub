// SPDX-License-Identifier: AGPL-3.0-only
use fs2::FileExt;
use rustsimhub_network_agent::{
    cellular_interface, interface_valid, lte_channel, rules, Policy, State, Usage,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[path = "registration.rs"]
mod registration;
#[path = "sms_storage.rs"]
mod sms_storage;

pub(crate) type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub(crate) const BASE: &str = "/var/lib/rustsimhub/rustsimhub-v1/system/network";
const OUTPUT: &str = "/run/rustsimhub-network";
pub(crate) const INPUT: &str = "/run/rustsimhub-network-input";
const LIMIT: usize = rustsimhub_network_agent::MAX_STATE_BYTES;
const INTERRUPTED_KEPT: usize = 4;

pub(crate) fn checked(p: &Path, uid: u32, mode: u32) -> Result<Vec<u8>> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(p)?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.uid() != uid
        || m.mode() & 0o777 != mode
        || m.nlink() != 1
        || m.len() > LIMIT as u64
    {
        return Err("unsafe network metadata".into());
    }
    let mut b = vec![];
    f.take(LIMIT as u64 + 1).read_to_end(&mut b)?;
    if b.len() > LIMIT {
        return Err("network file too large".into());
    }
    Ok(b)
}
fn directory(p: &str, mode: u32) -> Result<()> {
    let m = fs::symlink_metadata(p)?;
    if !m.is_dir() || m.uid() != 0 || m.mode() & 0o777 != mode {
        return Err("unsafe network directory".into());
    }
    Ok(())
}
/// A power cut or kill can leave any prefix of an uncommitted file behind. It is
/// never promoted, and must not stop the next write: this agent also feeds the
/// route check of SMS forwarding. Divergent private data is kept for inspection.
fn retire_interrupted(dir: &Path, name: &str, tmp: &Path, mode: u32) -> Result<()> {
    let m = fs::symlink_metadata(tmp)?;
    // A cut between creation and chmod leaves fewer bits than the target mode.
    if !m.is_file()
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.nlink() != 1
        || m.mode() & 0o7777 & !mode != 0
        || m.len() > LIMIT as u64
    {
        return Err("unsafe interrupted network file; retained".into());
    }
    // Runtime reports are regenerated every sample. A torn or absent committed
    // file is not touched here; its own reader decides.
    let redundant = mode != 0o600
        || m.len() == 0
        || fs::read(dir.join(name)).is_ok_and(|saved| fs::read(tmp).is_ok_and(|b| b == saved));
    if redundant {
        fs::remove_file(tmp)?;
    } else {
        // Newest first. Repeated power cuts cannot fill the data partition.
        let slot = |n: usize| dir.join(format!(".{name}.interrupted-{n}"));
        for n in (1..INTERRUPTED_KEPT).rev() {
            match fs::rename(slot(n), slot(n + 1)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        fs::rename(tmp, slot(1))?;
        eprintln!("rustsimhub-network-agent: kept an interrupted write of {name} for inspection");
    }
    File::open(dir)?.sync_all()?;
    Ok(())
}
pub(crate) fn publish(
    dir: &str,
    name: &str,
    value: &impl serde::Serialize,
    mode: u32,
) -> Result<()> {
    publish_bytes(dir, name, &serde_json::to_vec(value)?, mode)
}

// Only the periodic checkpoint may skip a write. A cached last value could
// miss a removed ledger or bypass recovery of an interrupted write.
fn checkpoint_meter(dir: &str, state: &State) -> Result<()> {
    let bytes = serde_json::to_vec(state)?;
    let base = Path::new(dir);
    let path = base.join("meter.json");
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            let saved = checked(&path, rustix::process::geteuid().as_raw(), 0o600)?;
            if saved == bytes {
                let pending = base.join(".meter.json.pending");
                return match fs::symlink_metadata(&pending) {
                    Ok(_) => retire_interrupted(base, "meter.json", &pending, 0o600),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e.into()),
                };
            }
            if !serde_json::from_slice::<State>(&saved)?.valid() {
                return Err("corrupt accounting; retained".into());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    publish_bytes(dir, "meter.json", &bytes, 0o600)
}

fn publish_bytes(dir: &str, name: &str, bytes: &[u8], mode: u32) -> Result<()> {
    if bytes.len() > LIMIT {
        return Err("network report too large".into());
    }
    let tmp = Path::new(dir).join(format!(".{name}.pending"));
    // The only directory writers are this singleton and Root.
    let create = || {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)
    };
    let mut f = match create() {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            retire_interrupted(Path::new(dir), name, &tmp, mode)?;
            create()?
        }
        Err(e) => return Err(e.into()),
    };
    f.set_permissions(fs::Permissions::from_mode(mode))?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(tmp, Path::new(dir).join(name))?;
    File::open(dir)?.sync_all()?;
    Ok(())
}
pub(crate) fn command(program: &str, args: &[&str], input: Option<&str>) -> Result<String> {
    if !["/usr/bin/nmcli", "/usr/bin/mmcli", "/usr/sbin/nft"].contains(&program) {
        return Err("unknown network tool".into());
    }
    bounded_command(program, args, input)
}
fn bounded_command(program: &str, args: &[&str], input: Option<&str>) -> Result<String> {
    let mut child = Command::new(program)
        .args(args)
        .env_clear()
        .env("LC_ALL", "C")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().ok_or("missing stdout")?;
    let reader = thread::spawn(move || {
        let mut b = vec![];
        stdout.take(LIMIT as u64 + 1).read_to_end(&mut b).map(|_| b)
    });
    if let Some(s) = input {
        child
            .stdin
            .take()
            .ok_or("missing stdin")?
            .write_all(s.as_bytes())?;
    }
    let end = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break Some(s);
        }
        if Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let b = reader.join().map_err(|_| "reader failed")??;
    if b.len() > LIMIT || !status.is_some_and(|s| s.success()) {
        return Err("bounded network tool failed".into());
    }
    Ok(String::from_utf8(b)?)
}
fn nft(script: &str) -> Result<()> {
    command("/usr/sbin/nft", &["-f", "-"], Some(script))?;
    Ok(())
}
fn counters() -> Result<(u64, u64)> {
    parse_counters(&command(
        "/usr/sbin/nft",
        &["-j", "list", "table", "inet", "rustsimhub_net"],
        None,
    )?)
}
fn parse_counters(output: &str) -> Result<(u64, u64)> {
    let v: Value = serde_json::from_str(output)?;
    let mut rx = None;
    let mut tx = None;
    for row in v["nftables"].as_array().ok_or("nft response")? {
        if let Some(c) = row.get("counter") {
            if c["family"] != "inet" || c["table"] != "rustsimhub_net" {
                return Err("foreign counter".into());
            }
            match c["name"].as_str() {
                Some("rx") => rx = c["bytes"].as_u64(),
                Some("tx") => tx = c["bytes"].as_u64(),
                _ => return Err("unexpected counter".into()),
            }
        }
    }
    Ok((rx.ok_or("missing rx")?, tx.ok_or("missing tx")?))
}
// Pair each counter with its own read time. Radio probes before a read and
// policy processing after it can both take a substantial part of a tick.
#[derive(Default)]
struct RateSampler {
    last: Option<(Instant, (u64, u64))>,
}

impl RateSampler {
    fn observe(&mut self, at: Instant, bytes: (u64, u64)) -> (Option<f64>, Option<f64>) {
        let Some((previous, (rx, tx))) = self.last.replace((at, bytes)) else {
            return (None, None);
        };
        let elapsed = at.saturating_duration_since(previous);
        if elapsed.is_zero() {
            return (None, None);
        }
        let seconds = elapsed.as_secs_f64();
        (
            bytes.0.checked_sub(rx).map(|n| n as f64 / seconds),
            bytes.1.checked_sub(tx).map(|n| n as f64 / seconds),
        )
    }
}

fn quota_exhausted() -> Result<bool> {
    let v: Value = serde_json::from_str(&command(
        "/usr/sbin/nft",
        &["-j", "list", "quota", "inet", "rustsimhub_net", "cap"],
        None,
    )?)?;
    for row in v["nftables"].as_array().ok_or("quota response")? {
        if let Some(q) = row.get("quota") {
            if q["name"] == "cap" && q["table"] == "rustsimhub_net" {
                return Ok(
                    q["used"].as_u64().unwrap_or(0) >= q["bytes"].as_u64().ok_or("quota bytes")?
                );
            }
        }
    }
    Err("missing quota".into())
}
// The ledger is sampled before the kernel quota. A packet rejected in between
// can consume the last allowance without appearing in the named byte counters.
// Rebuilding a chain for another interface must not grant that allowance again.
fn interface_quota(
    state: &mut State,
    usage: &mut Usage,
    sim_known: bool,
    installed: Option<u64>,
    exhausted: impl FnOnce() -> Result<bool>,
) -> Option<u64> {
    if !state.policy.enabled {
        return None;
    }
    if !sim_known || usage.clock_pending || usage.uncertain || usage.limit_reached {
        return Some(0);
    }
    if let Some(limit) = installed {
        // A zero allowance installs unconditional drops, not quota matches.
        // The fresh quota object in those rules has no useful usage counter.
        if limit == 0
            || exhausted().unwrap_or_else(|_| {
                state.uncertain = true;
                usage.uncertain = true;
                true
            })
        {
            usage.limit_reached = true;
            usage.remaining_bytes = 0;
            return Some(0);
        }
    }
    Some(usage.remaining_bytes)
}
/// Record the counters, or decide whether the reason they could not be recorded
/// is a gap. Waiting for the clock is not one unless the SIM changed meanwhile:
/// the held bytes could then belong to either card.
fn account(state: &mut State, boot: &str, sim: &str, now: i64, rx: u64, tx: u64) {
    if state.sample(boot, sim, now, rx, tx).is_ok() {
        return;
    }
    let swapped = !sim.is_empty() && !state.active_sim.is_empty() && sim != state.active_sim;
    if !state.clock_pending(now) || swapped {
        state.uncertain = true;
    }
}
/// Bytes that a stopping agent could not date and the next boot cannot recover.
fn undated_bytes(state: &State, boot: &str, rx: u64, tx: u64) -> bool {
    if state.counter_boot == boot {
        (rx, tx) != (state.last_rx, state.last_tx)
    } else {
        (rx, tx) != (0, 0)
    }
}
fn roaming_registration(radio: &Value) -> bool {
    radio["registration"]
        .as_str()
        .is_some_and(|value| value.starts_with("roaming"))
}
fn lifecycle(stop: bool) -> Result<()> {
    directory(BASE, 0o700)?;
    // Gate ordinary data before reading any ledger. Corrupt state must not take USB/NM down.
    let fresh = counters().is_err();
    if !stop {
        nft(&rules(
            &[
                "wwan0".into(),
                "wwan1".into(),
                "wwan2".into(),
                "wwan3".into(),
                "wwan4".into(),
                "wwan5".into(),
                "wwan6".into(),
                "wwan7".into(),
            ],
            Some(0),
            fresh,
        )?)?;
    }
    let file = Path::new(BASE).join("meter.json");
    let mut state: Option<State> = if file.try_exists()? {
        let s: State = serde_json::from_slice(&checked(&file, 0, 0o600)?)?;
        if !s.valid() {
            return Err("invalid accounting".into());
        }
        Some(s)
    } else {
        None
    };
    if stop {
        // Stop packets before the final durable checkpoint. Preserve named counters.
        nft(&rules(
            &[
                "wwan0".into(),
                "wwan1".into(),
                "wwan2".into(),
                "wwan3".into(),
                "wwan4".into(),
                "wwan5".into(),
                "wwan6".into(),
                "wwan7".into(),
            ],
            Some(0),
            false,
        )?)?;
        if let Some(ref mut s) = state {
            let (rx, tx) = counters()?;
            let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?
                .trim()
                .to_owned();
            let sim = s.active_sim.clone();
            if s.sample(&boot, &sim, now()?, rx, tx).is_err() && undated_bytes(s, &boot, rx, tx) {
                s.uncertain = true;
            }
            s.was_running = false;
            publish(BASE, "meter.json", s, 0o600)?;
        }
    } else if fresh {
        if let Some(ref mut s) = state {
            if s.was_running && s.policy.enabled {
                s.uncertain = true;
            }
            s.counter_boot.clear();
            s.last_rx = 0;
            s.last_tx = 0;
            publish(BASE, "meter.json", s, 0o600)?;
        }
    }
    Ok(())
}
fn now() -> Result<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_secs()
        .try_into()?)
}
pub(crate) fn uptime_ms() -> Result<u64> {
    Ok((fs::read_to_string("/proc/uptime")?
        .split_whitespace()
        .next()
        .ok_or("uptime")?
        .parse::<f64>()?
        * 1000.) as u64)
}
fn text(v: &Value, path: &str, max: usize) -> Option<String> {
    let s = v.pointer(path)?.as_str()?;
    if s.is_empty() || s == "--" || s.len() > max || s.chars().any(char::is_control) {
        None
    } else {
        Some(s.to_owned())
    }
}
fn numeric(v: &Value, path: &str) -> Option<f64> {
    let n = v.pointer(path)?.as_str()?.parse::<f64>().ok()?;
    n.is_finite().then_some(n)
}
fn fill_lte_sinr(cell: &mut Value, modem: &str, mut mmcli: impl FnMut(&[&str]) -> Result<String>) {
    if cell["technology"] != "lte" || !cell["sinr"].is_null() {
        return;
    }
    let Some(signal) = mmcli(&["-m", modem, "--signal-get", "-J", "--timeout=2"])
        .ok()
        .and_then(|response| serde_json::from_str::<Value>(&response).ok())
    else {
        return;
    };
    // LTE cell info can omit SINR even when ModemManager exposes LTE SNR.
    if let Some(snr) =
        numeric(&signal, "/modem/signal/lte/snr").filter(|snr| (-30.0..60.0).contains(snr))
    {
        cell["sinr"] = json!(snr);
    } else if signal
        .pointer("/modem/signal/refresh/rate")
        .and_then(Value::as_str)
        == Some("0")
    {
        // Set only the extended signal polling interval. The next sample reads
        // the result. Leave any existing polling interval in place.
        let _ = mmcli(&["-m", modem, "--signal-setup=15", "--timeout=2"]);
    }
}
fn collect_modem() -> Result<(String, Value)> {
    let list = command("/usr/bin/mmcli", &["-L"], None)?;
    let paths: Vec<_> = list
        .split_whitespace()
        .filter(|s| s.starts_with("/org/freedesktop/ModemManager1/Modem/"))
        .collect();
    if paths.len() != 1
        || !paths[0]
            .rsplit('/')
            .next()
            .unwrap_or("")
            .bytes()
            .all(|b| b.is_ascii_digit())
    {
        return Err("one modem required".into());
    }
    let p = paths[0];
    let all = serde_json::from_str(&command("/usr/bin/mmcli", &["-m", p, "-J"], None)?)?;
    Ok((p.to_owned(), all))
}
fn sim_key(all: &Value, salt: &str) -> Result<String> {
    let sim = text(all, "/modem/generic/sim", 100).ok_or("SIM unavailable")?;
    if !sim.starts_with("/org/freedesktop/ModemManager1/SIM/")
        || !sim
            .rsplit('/')
            .next()
            .unwrap_or("")
            .bytes()
            .all(|b| b.is_ascii_digit())
    {
        return Err("SIM path".into());
    }
    let simdata: Value =
        serde_json::from_str(&command("/usr/bin/mmcli", &["-i", &sim, "-J"], None)?)?;
    let iccid = rustsimhub_domain::canonical_sim_identifier(
        &text(&simdata, "/sim/properties/iccid", 32).ok_or("SIM unavailable")?,
    )
    .ok_or("invalid SIM")?;
    Ok(format!(
        "{:x}",
        Sha256::digest(format!("RustSimHub.NetworkMeter.v1\0{salt}\0{iccid}"))
    ))
}
fn collect_radio(salt: &str) -> Result<(Value, String, String)> {
    let (p, all) = collect_modem()?;
    let key = sim_key(&all, salt)?;
    let cells = command("/usr/bin/mmcli", &["-m", &p, "--get-cell-info", "-J"], None)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok());
    let mut cell = json!({"available":false,"bandwidth_mhz":null,"bandwidth_note":"ModemManager未提供当前带宽"});
    if let Some(rows) = cells
        .as_ref()
        .and_then(|v| v.pointer("/modem/generic/cell-info"))
        .and_then(Value::as_array)
    {
        for row in rows.iter().take(32) {
            let Some(s) = row.as_str().filter(|s| s.len() <= 2048) else {
                continue;
            };
            let fields: std::collections::HashMap<_, _> =
                s.split(", ").filter_map(|s| s.split_once(": ")).collect();
            if fields.get("serving") != Some(&"yes") {
                continue;
            }
            cell["available"] = true.into();
            for (from, to) in [
                ("cell type", "technology"),
                ("operator id", "operator_code"),
                ("tac", "tracking_area_code"),
                ("ci", "cell_id"),
                ("physical ci", "physical_cell_id"),
            ] {
                if let Some(v) = fields.get(from).filter(|v| {
                    v.len() <= 32
                        && v.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-".contains(&b))
                }) {
                    cell[to] = (*v).into();
                }
            }
            for field in ["earfcn", "rsrp", "rsrq", "timing advance", "sinr", "rssi"] {
                if let Some(n) = fields
                    .get(field)
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| v.is_finite())
                {
                    cell[field.replace(' ', "_")] = json!(n);
                }
            }
            if fields.get("cell type") == Some(&"lte") {
                if let Some(n) = fields
                    .get("earfcn")
                    .and_then(|s| s.parse::<u32>().ok())
                    .and_then(lte_channel)
                {
                    cell["channel_derived"] = serde_json::to_value(n)?;
                }
            }
            break;
        }
    }
    fill_lte_sinr(&mut cell, &p, |args| command("/usr/bin/mmcli", args, None));
    let list_field = |path: &str| -> Vec<String> {
        all.pointer(path)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .take(64)
                    .filter_map(|v| {
                        v.as_str()
                            .filter(|s| s.len() <= 40 && !s.chars().any(char::is_control))
                            .map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    Ok((
        json!({"available":true,"operator":text(&all,"/modem/3gpp/operator-name",128),"operator_code":text(&all,"/modem/3gpp/operator-code",8),"registration":text(&all,"/modem/3gpp/registration-state",32),"state":text(&all,"/modem/generic/state",32),"access_technologies":list_field("/modem/generic/access-technologies"),"signal_percent":numeric(&all,"/modem/generic/signal-quality/value"),"signal_recent":signal_quality_recent(&all),"configured_bands":list_field("/modem/generic/current-bands"),"supported_bands":list_field("/modem/generic/supported-bands"),"serving_cell":cell}),
        key,
        p,
    ))
}

fn signal_quality_recent(value: &Value) -> Option<bool> {
    let field = value.pointer("/modem/generic/signal-quality/recent")?;
    if let Some(flag) = field.as_bool() {
        return Some(flag);
    }
    match field.as_str()?.trim().to_ascii_lowercase().as_str() {
        "yes" | "true" | "1" => Some(true),
        "no" | "false" | "0" => Some(false),
        _ => None,
    }
}
fn mobile_data_radio(salt: &str) -> Result<crate::mobile_data::Radio> {
    let (_, modem) = collect_modem()?;
    let sim = sim_key(&modem, salt)?;
    let mut net_ports = modem
        .pointer("/modem/generic/ports")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|port| port.as_str()?.strip_suffix(" (net)"));
    let data_interface = net_ports.next().filter(|name| cellular_interface(name));
    let data_interface = data_interface
        .filter(|_| net_ports.next().is_none())
        .map(str::to_owned);
    let home = modem
        .pointer("/modem/3gpp/registration-state")
        .and_then(Value::as_str)
        == Some("home");
    let operator = text(&modem, "/modem/3gpp/operator-code", 8);
    Ok(crate::mobile_data::Radio {
        sim,
        home,
        operator,
        data_interface,
    })
}
struct DeviceSample {
    devices: Vec<Value>,
    ifaces: Vec<String>,
    active: Vec<String>,
    idle_gsm: Option<String>,
}

// Only a unique, explicitly disconnected modem is safe to reuse for display.
// Capture it before removing private connection identifiers from the report.
fn idle_gsm_device(devices: &[Value]) -> Option<&str> {
    let mut gsm = devices.iter().filter(|dev| dev["kind"] == "gsm");
    let dev = gsm.next()?;
    let name = dev["device"].as_str()?;
    (gsm.next().is_none()
        && interface_valid(name)
        && dev["state"].as_str()?.split_whitespace().next() == Some("30")
        && dev.get("connection_uuid")?.is_null())
    .then_some(name)
}

fn collect_devices() -> Result<DeviceSample> {
    let raw = command(
        "/usr/bin/nmcli",
        &["-t", "-f", "GENERAL,IP4,IP6", "device", "show"],
        None,
    )?;
    let mut devices = vec![];
    let mut map = serde_json::Map::new();
    let flush = |m: &mut serde_json::Map<String, Value>, out: &mut Vec<Value>| {
        if !m.is_empty() {
            out.push(Value::Object(std::mem::take(m)));
        }
    };
    for line in raw.lines() {
        let Some((field, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.replace("\\:", ":").replace("\\\\", "\\");
        if field == "GENERAL.DEVICE" {
            flush(&mut map, &mut devices);
        }
        if value.len() > 255 || value.chars().any(char::is_control) {
            return Err("device value out of bounds".into());
        }
        let key = match field {
            "GENERAL.DEVICE" => Some("device"),
            "GENERAL.TYPE" => Some("kind"),
            "GENERAL.IP-IFACE" => Some("interface"),
            "GENERAL.STATE" => Some("state"),
            "GENERAL.CON-UUID" => Some("connection_uuid"),
            "IP4.GATEWAY" => Some("gateway_ipv4"),
            "IP6.GATEWAY" => Some("gateway_ipv6"),
            _ => None,
        };
        if let Some(k) = key {
            map.insert(
                k.into(),
                if value.is_empty() || value == "--" {
                    Value::Null
                } else {
                    value.clone().into()
                },
            );
        }
        for (prefix, key) in [
            ("IP4.ADDRESS[", "ipv4"),
            ("IP6.ADDRESS[", "ipv6"),
            ("IP4.DNS[", "dns_ipv4"),
            ("IP6.DNS[", "dns_ipv6"),
        ] {
            if field.starts_with(prefix) {
                let a = map
                    .entry(key)
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .ok_or("bad address vector")?;
                if a.len() >= 16 {
                    return Err("address catalogue too large".into());
                }
                a.push(value.clone().into());
            }
        }
    }
    flush(&mut map, &mut devices);
    if devices.len() > 16 {
        return Err("device catalogue too large".into());
    }
    let idle_gsm = idle_gsm_device(&devices).map(str::to_owned);
    let mut ifaces = vec![];
    let mut active = vec![];
    for dev in &mut devices {
        let iface = dev["interface"]
            .as_str()
            .or_else(|| dev["device"].as_str())
            .unwrap_or("")
            .to_owned();
        if !interface_valid(&iface) {
            continue;
        }
        if dev["kind"] == "gsm" {
            dev["kind"] = "cellular".into();
            let uuid = dev["connection_uuid"].as_str().unwrap_or("").to_owned();
            if uuid.len() == 36
                && uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
                && dev["state"].as_str().is_some_and(|s| s.starts_with("100 "))
            {
                let apn = command(
                    "/usr/bin/nmcli",
                    &["-g", "gsm.apn", "connection", "show", "uuid", &uuid],
                    None,
                )
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| {
                    s.len() <= 100
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                });
                dev["apn"] = json!(apn);
                if cellular_interface(&iface)
                    && !matches!(apn.as_deref(), Some("ims" | "sos" | "emergency"))
                {
                    ifaces.push(iface);
                    active.push(uuid);
                }
            }
            dev["counter_source"] = "nftables-ip-packets".into();
        } else {
            for (name, key) in [("rx_bytes", "rx_bytes"), ("tx_bytes", "tx_bytes")] {
                dev[key] = json!(fs::read_to_string(format!(
                    "/sys/class/net/{iface}/statistics/{name}"
                ))
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok()));
            }
            dev["counter_source"] = "kernel-interface".into();
        }
        dev.as_object_mut()
            .ok_or("device")?
            .remove("connection_uuid");
    }
    ifaces.sort();
    ifaces.dedup();
    if ifaces.is_empty() {
        ifaces.push("wwan0".into());
    }
    Ok(DeviceSample {
        devices,
        ifaces,
        active,
        idle_gsm,
    })
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    schema: u16,
    request_id: String,
    boot_id: String,
    expires_uptime_ms: u64,
    policy: Policy,
    #[serde(default)]
    acknowledge_meter_gap: bool,
}
fn input(state: &mut State, boot: &str) -> Result<()> {
    let file = Path::new(INPUT).join("policy.json");
    if !file.try_exists()? {
        return Ok(());
    }
    let r: Request = serde_json::from_slice(&checked(&file, 986, 0o640)?)?;
    let now = uptime_ms()?;
    if r.schema != 1
        || r.request_id.len() != 36
        || !r
            .request_id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-')
        || !r.policy.valid()
        || r.boot_id != boot
        || r.expires_uptime_ms < now
        || r.expires_uptime_ms > now + 20_000
    {
        return Ok(());
    }
    if r.request_id == state.last_request {
        return Ok(());
    }
    if r.acknowledge_meter_gap {
        state.acknowledge(self::now()?);
    }
    state.policy = r.policy;
    state.last_request = r.request_id;
    Ok(())
}
// A single optional reader must never block the data guard, even if the
// proxy does not accept connections. Discard late results across SIM changes.
#[derive(Default)]
struct ImsMonitor {
    reader: Option<thread::JoinHandle<Option<Value>>>,
    started: Option<Instant>,
    sample: Option<Value>,
    line: Option<(String, String, String)>,
    observed: i64,
    reading_at: i64,
}

impl ImsMonitor {
    fn update(&mut self, radio: &mut Value, sim: &str, now: i64) {
        let reg = radio["registration"].as_str().unwrap_or_default();
        let operator = radio["operator_code"].as_str().unwrap_or_default();
        let current = (!sim.is_empty()
            && !operator.is_empty()
            && matches!(
                reg,
                "home" | "roaming" | "home-csfb-not-preferred" | "roaming-csfb-not-preferred"
            ))
        .then(|| (sim.to_owned(), operator.to_owned(), reg.to_owned()));
        if current != self.line {
            self.line = current;
            self.sample = None;
            self.started = None;
        }
        if self
            .reader
            .as_ref()
            .is_some_and(thread::JoinHandle::is_finished)
        {
            let value = self.reader.take().and_then(|h| h.join().ok()).flatten();
            if self
                .started
                .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
            {
                self.sample = value;
                self.reading_at = self.observed;
            }
        }
        if self.line.is_some()
            && self.reader.is_none()
            && self
                .started
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(20))
        {
            self.started = Some(Instant::now());
            self.observed = now;
            self.reader = thread::Builder::new()
                .name("ims-status".into())
                .spawn(|| crate::voice_domain::read_ims().ok())
                .ok();
        }
        if let Some(value) = self
            .sample
            .as_ref()
            .filter(|_| (0..25).contains(&now.saturating_sub(self.reading_at)))
        {
            radio["ims"] = value.clone();
            radio["ims"]["sampled_at"] = self.reading_at.into();
            return;
        }
        if let Some(obj) = radio.as_object_mut() {
            obj.remove("ims");
        }
    }
}

// An optional bounded journal independent of the data guard. A missing sample
// is a gap. Persist at most once per five-minute slot, never a device number.
#[derive(Default, Deserialize, serde::Serialize)]
struct RadioHistory {
    boot: String,
    boots: u64,
    sim: String,
    points: Vec<(i64, u8)>,
}
impl RadioHistory {
    fn start(&mut self, boot: &str) -> bool {
        if self.boot == boot {
            return false;
        }
        self.boot = boot.into();
        self.boots = self.boots.saturating_add(1);
        true
    }
    fn observe(&mut self, sim: &str, radio: &Value, now: i64) -> bool {
        if sim.is_empty() {
            return false;
        }
        let changed = self.sim != sim;
        if changed {
            self.points.clear();
            self.sim = sim.into();
        }
        if now < 1_600_000_000 {
            return changed;
        }
        let slot = now / 300;
        self.points
            .retain(|&(t, p)| t > slot - 288 && t <= slot && p <= 100);
        if self.points.last().is_some_and(|p| p.0 == slot) || radio["signal_recent"] != true {
            return changed;
        }
        if let Some(v) = radio["signal_percent"]
            .as_f64()
            .filter(|v| (0.0..=100.0).contains(v))
        {
            self.points.push((slot, v.round() as u8));
            if self.points.len() > 288 {
                self.points.remove(0);
            }
            return true;
        }
        changed
    }
}
fn boot_reason(cmdline: &str) -> &'static str {
    for arg in cmdline.split_ascii_whitespace() {
        if let Some(reason) = arg.strip_prefix("androidboot.bootreason=") {
            return match reason {
                "reboot" | "restart" => "reboot",
                "watchdog" | "wdog" => "watchdog",
                "kernel_panic" | "panic" => "panic",
                "powerkey" | "power_on" => "power",
                _ => "unknown",
            };
        }
    }
    "unknown"
}

pub fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--build-info"] {
        println!(
            "{}",
            json!({"component":"network-agent","schema":1,"source_archive_sha256":option_env!("RUSTSIMHUB_BUILD_SOURCE_SHA256"),"arbitrary_commands":false,"apn_autoactivation":false})
        );
        return Ok(());
    }
    if rustix::process::geteuid().as_raw() != 0 {
        return Err("Root service required".into());
    }
    if args.len() == 1
        && [
            "--voice-domain-get",
            "--voice-domain-ps-preferred",
            "--voice-domain-cs-preferred",
        ]
        .contains(&args[0].as_str())
    {
        return crate::voice_domain::run(&args[0]);
    }
    if args == ["--early-guard"] {
        return lifecycle(false);
    }
    if args == ["--checkpoint-stop"] {
        return lifecycle(true);
    }
    if args == ["--sample-sim-sms-storage"] {
        return sms_storage::collect();
    }
    if !args.is_empty() {
        return Err("unknown operation".into());
    }
    directory(BASE, 0o700)?;
    directory(OUTPUT, 0o750)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
        .open(Path::new(BASE).join(".lock"))?;
    lock.try_lock_exclusive()?;
    let file = Path::new(BASE).join("meter.json");
    let mut state: State = if file.try_exists()? {
        serde_json::from_slice(&checked(&file, 0, 0o600)?)?
    } else {
        let mut salt = [0u8; 32];
        getrandom::fill(&mut salt).map_err(|_| "entropy unavailable")?;
        State::new(salt.iter().map(|b| format!("{b:02x}")).collect())
    };
    if !state.valid() {
        return Err("corrupt accounting; retained".into());
    }
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?
        .trim()
        .to_owned();
    let mut fresh = false;
    if counters().is_err() {
        nft(&rules(
            &["wwan0".into()],
            state.policy.enabled.then_some(0),
            true,
        )?)?;
        fresh = true;
    }
    if fresh && state.was_running && state.policy.enabled {
        state.uncertain = true;
    }
    if fresh {
        state.counter_boot.clear();
        state.last_rx = 0;
        state.last_tx = 0;
    }
    state.was_running = true;
    publish(BASE, "meter.json", &state, 0o600)?;
    let mut rates = RateSampler::default();
    let mut last_radio = Instant::now() - Duration::from_secs(30);
    let mut radio = json!({"available":false});
    let mut ims = ImsMonitor::default();
    let mut registration = registration::Monitor::default();
    let history_path = Path::new(BASE).join("observations.json");
    let mut history = if history_path.try_exists().ok() == Some(false) {
        Some(RadioHistory::default())
    } else {
        checked(&history_path, 0, 0o600)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<RadioHistory>(&bytes).ok())
            .filter(|h| h.points.len() <= 288 && h.points.windows(2).all(|p| p[0].0 < p[1].0))
    };
    let mut dirty = history.as_mut().is_some_and(|h| h.start(&boot));
    let reason = boot_reason(&fs::read_to_string("/proc/cmdline").unwrap_or_default());
    let mut sim = String::new();
    let mut applied: Option<(Vec<String>, Option<u64>, String)> = None;
    let mut last_save = Instant::now();
    let mut roaming = crate::roaming::Monitor::new();
    let mut mobile = crate::mobile_data::Monitor::new(&boot);
    loop {
        let timestamp = now()?;
        let tick = Instant::now();
        let roam_request = roaming.pending(&boot);
        let mobile_request = mobile.pending(&boot);
        let mut fresh_modem = None;
        if roam_request.is_some()
            || mobile_request.is_some()
            || last_radio.elapsed() >= Duration::from_secs(15)
        {
            match collect_radio(&state.salt) {
                Ok((r, s, modem)) => {
                    radio = r;
                    sim = s;
                    fresh_modem = Some(modem);
                }
                Err(_) => {
                    registration.interrupted();
                    radio = json!({"available":false});
                    sim.clear();
                }
            }
            last_radio = Instant::now();
        }
        let DeviceSample {
            devices,
            ifaces,
            active,
            idle_gsm,
        } = match collect_devices() {
            Ok(v) => v,
            Err(_) => {
                registration.interrupted();
                thread::sleep(Duration::from_secs(2));
                continue;
            }
        };
        let (rx, tx) = counters()?;
        let (rate_rx, rate_tx) = rates.observe(Instant::now(), (rx, tx));
        account(&mut state, &boot, &sim, timestamp, rx, tx);
        let old = state.policy.clone();
        let request_before = state.last_request.clone();
        let _ = input(&mut state, &boot);
        let changed = old != state.policy || request_before != state.last_request;
        if changed {
            publish(BASE, "meter.json", &state, 0o600)?;
            last_save = tick;
        }
        let mut usage = state.report(timestamp)?;
        // Interface changes reuse the same quota across all measured links.
        let quota_key = format!(
            "{}:{}:{}:{}:{}:{}",
            usage.period_start,
            usage.clock_pending,
            state.last_request,
            state.active_sim,
            state.uncertain,
            sim.is_empty()
        );
        // The kernel quota speaks only for the period and SIM it was set for.
        let installed = applied
            .as_ref()
            .filter(|(_, _, key)| key == &quota_key)
            .and_then(|(_, limit, _)| *limit);
        let remaining = interface_quota(
            &mut state,
            &mut usage,
            !sim.is_empty(),
            installed,
            quota_exhausted,
        );
        let should_apply = applied.as_ref().is_none_or(|(i, limit, k)| {
            i != &ifaces || k != &quota_key || (remaining == Some(0) && *limit != Some(0))
        });
        if should_apply {
            nft(&rules(&ifaces, remaining, false)?)?;
            applied = Some((ifaces.clone(), remaining, quota_key));
        }
        let limit_reached = usage.limit_reached && !usage.clock_pending;
        if state.policy.enabled && (limit_reached || sim.is_empty()) {
            // Disconnect only the NM ordinary-data profiles observed this tick. Never radio/IMS.
            for uuid in &active {
                let _ = command(
                    "/usr/bin/nmcli",
                    &["-w", "3", "connection", "down", "uuid", uuid],
                    None,
                );
            }
        }
        if registration.network_idle(
            &devices,
            roam_request.is_some() || mobile_request.is_some() || !active.is_empty(),
        ) {
            if let Some(modem) = fresh_modem {
                registration.tick(&radio, &sim, &modem, &state.salt, || {
                    roaming.pending(&boot).is_some() || mobile.pending(&boot).is_some()
                });
            }
        }
        let data_roaming = roaming.tick(&sim, roam_request);
        let mobile_data = mobile.tick(
            &sim,
            radio["operator_code"].as_str().filter(|code| {
                radio["registration"] == "home" && crate::mobile_data::default_apn(code).is_some()
            }),
            mobile_request,
            crate::mobile_data::Guard {
                quota_enabled: state.policy.enabled,
                blocked: state.policy.enabled
                    && (state.uncertain || usage.limit_reached || usage.remaining_bytes == 0),
                measured_interfaces: &ifaces,
                idle_gsm: idle_gsm.as_deref(),
            },
            || mobile_data_radio(&state.salt),
        );
        // Data was allowed at home. Crossing a border must not carry it along
        // unless this SIM's owner turned data roaming on.
        if roaming_registration(&radio) {
            if let Some(uuid) = mobile.home_only_active() {
                let _ = command(
                    "/usr/bin/nmcli",
                    &["-w", "3", "connection", "down", "uuid", uuid],
                    None,
                );
            }
        }
        ims.update(&mut radio, &sim, timestamp);
        let sms_storage = sms_storage::current(&boot, &sim);
        let mut status = json!({"schema":1,"sms_storage":sms_storage,"data_roaming":data_roaming,"mobile_data":mobile_data,"available":true,"sample_unix_seconds":timestamp,"boot_id":boot,"devices":devices,"cellular":radio,"policy":state.policy,"usage":usage,"rx_bytes":rx,"tx_bytes":tx,"rx_bytes_per_second":rate_rx,"tx_bytes_per_second":rate_tx,"counter_source":"nftables-ip-packets","limit_enforcement":"shared-kernel-quota-and-NM-disconnect","accounting_note":"按当前SIM分开，Asia/Shanghai自然月；本机IP层估算，运营商账单为准；异常掉电可能缺最后5秒，开机校时前的流量在校时后计入，限额开启时计量不确定会阻断普通数据","last_request_id":state.last_request,"policy_applied":applied.is_some(),"hardware_mutations":state.policy.enabled,"apn_autoactivation":false});
        status["registration_recovery"] = registration.status();
        if registration.attempted() {
            status["hardware_mutations"] = true.into();
        }
        if let Some(h) = history.as_mut() {
            dirty |= h.observe(&sim, &radio, timestamp);
            if dirty {
                if publish(BASE, "observations.json", h, 0o600).is_err() {
                    history = None;
                }
                dirty = false;
            }
        }
        if let Some(h) = &history {
            status["observed_boots"] = h.boots.into();
            status["boot_reason"] = reason.into();
            if !sim.is_empty() && sim == h.sim {
                status["cellular"]["signal_history"] = json!(&h.points);
            }
        }
        publish(OUTPUT, "status.json", &status, 0o640)?;
        if last_save.elapsed() >= Duration::from_secs(5) {
            checkpoint_meter(BASE, &state)?;
            last_save = Instant::now();
        }
        thread::sleep(Duration::from_secs(2));
    }
}

#[cfg(test)]
#[path = "linux_tests.rs"]
mod tests;
