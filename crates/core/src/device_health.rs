// SPDX-License-Identifier: AGPL-3.0-only
//! Device trends, health checks and the notices derived from them. Everything
//! here is read-only and leaves as fixed codes and numbers: no phone number,
//! SIM or hardware identifier, address, SSID, message text or log line. The
//! page owns the wording and never receives anything to execute.
use rustsimhub_auth::{Auth, Error, Result};
use rustsimhub_storage::LineStatus;
use rustsimhub_wire::AuthCommand;
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, VecDeque},
    path::Path,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const INTERVAL: u64 = 60;
/// Two samples further apart than this have an unmeasured interval between them.
const GAP: u64 = INTERVAL * 5 / 2;
const CAPACITY: usize = 1440;
const MAX_POINTS: usize = 240;
const WARM_C: f32 = 75.0;
const HOUR: u64 = 3600;
const METRICS: usize = 9;
const FIELDS: [&str; METRICS] = [
    "cpu_percent",
    "memory_percent",
    "temperature_c",
    "system_storage_percent",
    "data_storage_percent",
    "wifi_rx_bytes_per_second",
    "wifi_tx_bytes_per_second",
    "mobile_rx_bytes_per_second",
    "mobile_tx_bytes_per_second",
];

/// Long-running services. `(id, process name)`.
const WATCHED: [(&str, &str); 5] = [
    ("network_manager", "NetworkManager"),
    ("modem_manager", "ModemManager"),
    ("network_agent", "rustsimhub-network-agent"),
    ("web", "rustsimhub-edge"),
    ("status_light", "rustsimhub-status-led"),
];

#[derive(Clone, Copy)]
struct Sample {
    at: u64,
    values: [Option<f32>; METRICS],
}

#[derive(Clone, Default)]
struct Service {
    pids: BTreeSet<u64>,
    seen: bool,
    missing: u32,
    restarts: VecDeque<u64>,
}
impl Service {
    fn observe(&mut self, now: u64, pids: BTreeSet<u64>) {
        self.restarts.retain(|at| now.saturating_sub(*at) < HOUR);
        if pids.is_empty() {
            self.missing = self.missing.saturating_add(1);
            return;
        }
        // One-shot helpers can share the name, so a restart means that no
        // earlier process is left.
        if self.seen && self.pids.is_disjoint(&pids) && self.restarts.len() < 64 {
            self.restarts.push_back(now);
        }
        self.seen = true;
        self.missing = 0;
        self.pids = pids;
    }
}

/// Cumulative counters as read once. A changed `source` starts over.
#[derive(Clone, PartialEq)]
struct Counter {
    source: String,
    rx: u64,
    tx: u64,
}

#[derive(Default)]
struct Monitor {
    samples: VecDeque<Sample>,
    cpu: Option<(u64, u64)>,
    wifi: Option<Counter>,
    mobile: Option<Counter>,
    services: [Service; WATCHED.len()],
    /// The process list was complete, so an absent name means a stopped service.
    services_visible: bool,
}

struct Reading {
    at: u64,
    system: Value,
    wifi: Option<Counter>,
    mobile: Option<Counter>,
    processes: Option<Value>,
}

fn used(system: &Value, total: &str, free: &str) -> Option<f32> {
    let (total, free) = (system[total].as_u64()?, system[free].as_u64()?);
    (total > 0 && free <= total).then(|| ((total - free) as f64 * 100.0 / total as f64) as f32)
}

fn rate(old: &Option<Counter>, new: &Option<Counter>, seconds: u64) -> [Option<f32>; 2] {
    let (Some(old), Some(new)) = (old, new) else {
        return [None; 2];
    };
    if old.source != new.source || new.rx < old.rx || new.tx < old.tx || seconds == 0 {
        return [None; 2];
    }
    [new.rx - old.rx, new.tx - old.tx].map(|bytes| Some((bytes as f64 / seconds as f64) as f32))
}

impl Monitor {
    fn record(&mut self, reading: Reading) {
        let Reading {
            at,
            system,
            wifi,
            mobile,
            processes,
        } = reading;
        let since = self
            .samples
            .back()
            .map(|last| at.saturating_sub(last.at))
            .filter(|elapsed| (1..=GAP).contains(elapsed));
        let ticks = system["cpu_busy_ticks"]
            .as_u64()
            .zip(system["cpu_total_ticks"].as_u64());
        let cpu = since.and(self.cpu.zip(ticks)).and_then(|(old, new)| {
            let (busy, total) = (new.0.checked_sub(old.0)?, new.1.checked_sub(old.1)?);
            (total > 0 && busy <= total).then(|| (busy as f64 * 100.0 / total as f64) as f32)
        });
        let wifi_rate = since.map_or([None; 2], |s| rate(&self.wifi, &wifi, s));
        let mobile_rate = since.map_or([None; 2], |s| rate(&self.mobile, &mobile, s));
        self.samples.push_back(Sample {
            at,
            values: [
                cpu,
                used(&system, "memory_total_bytes", "memory_available_bytes"),
                system["temperature_c"].as_f64().map(|v| v as f32),
                used(&system, "storage_total_bytes", "storage_free_bytes"),
                used(
                    &system,
                    "data_storage_total_bytes",
                    "data_storage_free_bytes",
                ),
                wifi_rate[0],
                wifi_rate[1],
                mobile_rate[0],
                mobile_rate[1],
            ],
        });
        while self.samples.len() > CAPACITY {
            self.samples.pop_front();
        }
        (self.cpu, self.wifi, self.mobile) = (ticks, wifi, mobile);
        self.observe_processes(at, processes.as_ref());
    }

    fn observe_processes(&mut self, at: u64, list: Option<&Value>) {
        let rows = list
            .filter(|list| list["truncated"] == false)
            .and_then(|list| list["processes"].as_array());
        // A sandbox that hides other users' processes also hides PID 1.
        self.services_visible = rows.is_some_and(|rows| rows.iter().any(|row| row["pid"] == 1));
        let Some(rows) = rows.filter(|_| self.services_visible) else {
            return;
        };
        for ((_, name), service) in WATCHED.iter().zip(&mut self.services) {
            // The kernel keeps 15 bytes of a process name.
            let comm = &name[..name.len().min(15)];
            service.observe(
                at,
                rows.iter()
                    .filter(|row| row["name"] == comm)
                    .filter_map(|row| row["pid"].as_u64())
                    .collect(),
            );
        }
    }

    fn trend(&self, now: u64, window: u64) -> Value {
        let start = now.saturating_sub(window);
        let age = |at: u64| now.saturating_sub(at);
        let samples: Vec<_> = self.samples.iter().filter(|s| s.at >= start).collect();
        let mut gaps = vec![];
        let mut edge = start;
        // Before the first sample, and after the last one, nothing was measured.
        for at in samples.iter().map(|s| s.at).chain([now]) {
            if at.saturating_sub(edge) > GAP {
                gaps.push(json!([age(edge), age(at)]));
            }
            edge = at;
        }
        if gaps.len() > 64 {
            gaps.drain(..gaps.len() - 64);
        }
        let group = (window / INTERVAL).div_ceil(MAX_POINTS as u64).max(1) as usize;
        let mut points = vec![];
        let mut chunk: Vec<&Sample> = vec![];
        let mut flush = |chunk: &mut Vec<&Sample>| {
            let Some(last) = chunk.last() else { return };
            let mut row = vec![json!(age(last.at))];
            for metric in 0..METRICS {
                let known: Vec<f32> = chunk.iter().filter_map(|s| s.values[metric]).collect();
                row.push(if known.is_empty() {
                    Value::Null
                } else {
                    rounded(known.iter().sum::<f32>() / known.len() as f32)
                });
            }
            points.push(Value::Array(row));
            chunk.clear();
        };
        for sample in &samples {
            if chunk.len() == group || chunk.last().is_some_and(|last| sample.at - last.at > GAP) {
                flush(&mut chunk);
            }
            chunk.push(sample);
        }
        flush(&mut chunk);
        let peaks: Vec<Value> = (0..METRICS)
            .map(|metric| {
                samples
                    .iter()
                    .filter_map(|s| s.values[metric])
                    .reduce(f32::max)
                    .map_or(Value::Null, rounded)
            })
            .collect();
        json!({
            "window_seconds": window,
            "interval_seconds": INTERVAL,
            "point_seconds": INTERVAL * group as u64,
            "samples": samples.len(),
            "fields": FIELDS,
            "points": points,
            "peaks": peaks,
            "gaps": gaps,
        })
    }

    /// Mean CPU use of the last ten minutes, if most of them were measured.
    fn sustained_cpu(&self, now: u64) -> Option<f32> {
        let known: Vec<f32> = self
            .samples
            .iter()
            .filter(|s| now.saturating_sub(s.at) <= 600)
            .filter_map(|s| s.values[0])
            .collect();
        (known.len() >= 8).then(|| known.iter().sum::<f32>() / known.len() as f32)
    }

    // Correlate raw (not chart-averaged) minute samples. This is a reason
    // to investigate load, never an estimate of current draw or wattage.
    fn hot_load(&self, now: u64) -> Option<f32> {
        let mut latest = self.samples.iter().rev();
        let mut newer = self.samples.back()?.at;
        if now.checked_sub(newer)? > 90 {
            return None;
        }
        let mut total = 0.0;
        for i in 0..5 {
            let sample = latest.next()?;
            let cpu = sample.values[0]?;
            if (i != 0 && !(45..=90).contains(&newer.checked_sub(sample.at)?))
                || cpu < 70.0
                || sample.values[2]? < WARM_C
            {
                return None;
            }
            total += cpu;
            newer = sample.at;
        }
        Some(total / 5.0)
    }
}

/// Tenths for percentages and degrees, whole bytes for rates.
fn rounded(value: f32) -> Value {
    if value >= 1000.0 {
        json!(value.round() as u64)
    } else {
        json!((f64::from(value) * 10.0).round() / 10.0)
    }
}

fn monitor() -> &'static Mutex<Monitor> {
    static MONITOR: OnceLock<Mutex<Monitor>> = OnceLock::new();
    MONITOR.get_or_init(|| Mutex::new(Monitor::default()))
}

pub(crate) fn uptime() -> Option<u64> {
    std::fs::read_to_string("/proc/uptime")
        .ok()?
        .split('.')
        .next()?
        .parse()
        .ok()
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn read() -> Option<Reading> {
    let number = |value: &Value| value.as_str()?.parse::<u64>().ok();
    let wifi = crate::network_diagnostics::wifi_counters(Path::new("/sys/class/net/wlan0"))
        .and_then(|c| {
            Some(Counter {
                source: format!("{}:{}", c["ifindex"], c["link_generation"]),
                rx: number(&c["rx_bytes"])?,
                tx: number(&c["tx_bytes"])?,
            })
        });
    let mobile = crate::network_diagnostics::snapshot().ok().and_then(|n| {
        Some(Counter {
            source: "agent".into(),
            rx: n["rx_bytes"].as_u64()?,
            tx: n["tx_bytes"].as_u64()?,
        })
    });
    Some(Reading {
        at: uptime()?,
        system: crate::system_status::snapshot(),
        wifi,
        mobile,
        processes: crate::system_status::processes(),
    })
}

/// Sample once a minute. The history lives in memory: a minute-by-minute write
/// would wear the flash, and a restart shows as an unmeasured interval.
pub(crate) async fn run() {
    let mut tick = tokio::time::interval(Duration::from_secs(INTERVAL));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let _ = tokio::task::spawn_blocking(|| {
            if let (Some(reading), Ok(mut monitor)) = (read(), monitor().lock()) {
                monitor.record(reading);
            }
        })
        .await;
    }
}

struct Facts<'a> {
    now: i64,
    uptime: u64,
    line_status: LineStatus,
    system: &'a Value,
    network: Option<&'a Value>,
    /// `None` if the state could not be read, which is not "switched off".
    forwarding: Option<&'a Value>,
    has_status_light: bool,
}

fn check(id: &str, area: &str, level: &str, reason: &str) -> Value {
    json!({"id":id,"area":area,"level":level,"reason":reason})
}

fn threshold(id: &str, value: Option<f32>, warning: f32, critical: f32) -> Value {
    let Some(value) = value else {
        return check(id, "device", "unknown", "unread");
    };
    let (level, reason) = if value >= critical {
        ("critical", "high")
    } else if value >= warning {
        ("warning", "high")
    } else {
        ("ok", "ok")
    };
    let mut row = check(id, "device", level, reason);
    row["value"] = rounded(value);
    row
}

fn evaluate(monitor: &Monitor, facts: &Facts) -> Vec<Value> {
    let system = facts.system;
    let mut rows = vec![
        threshold("cpu", monitor.sustained_cpu(facts.uptime), 90.0, 101.0),
        threshold(
            "memory",
            used(system, "memory_total_bytes", "memory_available_bytes"),
            90.0,
            95.0,
        ),
        threshold(
            "temperature",
            system["temperature_c"].as_f64().map(|v| v as f32),
            WARM_C,
            90.0,
        ),
        threshold(
            "system_storage",
            used(system, "storage_total_bytes", "storage_free_bytes"),
            90.0,
            97.0,
        ),
        threshold(
            "data_storage",
            used(
                system,
                "data_storage_total_bytes",
                "data_storage_free_bytes",
            ),
            85.0,
            95.0,
        ),
        if facts.now >= crate::opensource_notice::MIN_VALID_UNIX_SECS {
            check("clock", "device", "ok", "ok")
        } else {
            check("clock", "device", "warning", "unsynced")
        },
    ];
    if system["temperature_c"]
        .as_f64()
        .is_some_and(|v| v >= f64::from(WARM_C))
    {
        if let Some(cpu) = monitor.hot_load(facts.uptime) {
            let mut row = check("power", "device", "warning", "hot_load");
            row["value"] = rounded(cpu);
            rows.push(row);
        }
    }
    rows.push(match monitor.samples.back() {
        None => check("sampling", "device", "unknown", "starting"),
        Some(last) if facts.uptime.saturating_sub(last.at) > GAP => {
            let mut row = check("sampling", "device", "warning", "stale");
            row["value"] = facts.uptime.saturating_sub(last.at).into();
            row
        }
        Some(_) => check("sampling", "device", "ok", "ok"),
    });
    for ((id, _), service) in WATCHED.iter().zip(&monitor.services) {
        if *id == "status_light" && !facts.has_status_light {
            continue;
        }
        let (level, reason, value) = if !monitor.services_visible {
            ("unknown", "unread", None)
        } else if service.missing >= 2 {
            ("critical", "stopped", None)
        } else if service.restarts.len() >= 3 {
            ("warning", "restarting", Some(service.restarts.len()))
        } else {
            ("ok", "ok", None)
        };
        let mut row = check("service", "device", level, reason);
        row["service"] = (*id).into();
        if let Some(value) = value {
            row["value"] = value.into();
        }
        rows.push(row);
    }
    network_checks(facts, &mut rows);
    delivery_checks(facts.forwarding, &mut rows);
    rows
}

fn network_checks(facts: &Facts, rows: &mut Vec<Value>) {
    let network = |id, level, reason| check(id, "network", level, reason);
    rows.push(match facts.line_status {
        LineStatus::Ready => network("sim", "ok", "ok"),
        LineStatus::Observing => network("sim", "info", "observing"),
        LineStatus::Absent => network("sim", "warning", "absent"),
        LineStatus::Locked => network("sim", "warning", "locked"),
        LineStatus::Unavailable => network("sim", "warning", "unavailable"),
    });
    rows.push(match facts.system["wifi"]["connected"].as_bool() {
        Some(true) => network("wifi", "ok", "ok"),
        // USB alone is a normal way to run the device.
        Some(false) => network("wifi", "info", "disconnected"),
        None => network("wifi", "unknown", "unread"),
    });
    let Some(value) = facts.network else {
        rows.push(network("network_monitor", "warning", "stale"));
        return;
    };
    rows.push(network("network_monitor", "ok", "ok"));
    let registration = value["cellular"]["registration"]
        .as_str()
        .unwrap_or_default();
    rows.push(match registration {
        "home-sms-only" | "roaming-sms-only" => network("registration", "warning", "sms_only"),
        r if r.starts_with("home") => network("registration", "ok", "ok"),
        r if r.starts_with("roaming") => network("registration", "info", "roaming"),
        "denied" => network("registration", "critical", "denied"),
        "searching" => network("registration", "warning", "searching"),
        "idle" | "emergency-only" => network("registration", "warning", "unregistered"),
        _ => network("registration", "unknown", "unread"),
    });
    let usage = &value["usage"];
    rows.push(if usage["clock_pending"] == true {
        network("metering", "warning", "clock_pending")
    } else if usage["uncertain"] == true {
        network("metering", "warning", "uncertain")
    } else if value["policy"]["enabled"] == true && usage["limit_reached"] == true {
        network("metering", "warning", "limit_reached")
    } else if usage["uncertain"] == false {
        network("metering", "ok", "ok")
    } else {
        network("metering", "unknown", "unread")
    });
}

fn delivery_checks(forwarding: Option<&Value>, rows: &mut Vec<Value>) {
    let delivery = |id, level, reason| check(id, "delivery", level, reason);
    let Some(status) = forwarding else {
        rows.push(delivery("forwarding", "unknown", "unread"));
        return;
    };
    if status["configured"] != true {
        rows.push(delivery("forwarding", "info", "unconfigured"));
        return;
    }
    if status["enabled"] != true {
        rows.push(delivery("forwarding", "info", "off"));
        return;
    }
    rows.push(
        if status["state"] == "running" && status["process_state_verified"] == true {
            delivery("forwarding", "ok", "ok")
        } else {
            let mut row = delivery("forwarding", "critical", "stopped");
            if let Some(attempts) = status["recovery"]["attempts"].as_u64() {
                row["reason"] = "recovering".into();
                row["value"] = attempts.into();
            }
            row
        },
    );
    if let Some(seconds) = status["oldest_pending_seconds"].as_i64() {
        let (level, reason) = if seconds > 600 {
            ("warning", "waiting")
        } else {
            ("ok", "ok")
        };
        let mut row = delivery("backlog", level, reason);
        row["value"] = seconds.into();
        rows.push(row);
    }
}

/// The call store writes `YYYY-MM-DDTHH:MM:SSZ` only.
fn stored_time(text: &str) -> Option<i64> {
    let (date, clock) = text.strip_suffix('Z')?.split_once('T')?;
    let day = crate::prepaid::CivilDate::parse(date)?.to_days();
    let mut parts = clock.split(':').map(|part| part.parse::<i64>().ok());
    let (hour, minute, second) = (parts.next()??, parts.next()??, parts.next()??);
    (parts.next().is_none()
        && (0..24).contains(&hour)
        && (0..60).contains(&minute)
        && (0..60).contains(&second))
    .then_some(day * 86_400 + hour * 3600 + minute * 60 + second)
}

fn prepaid_notice(line: u64, status: &Value) -> Option<Value> {
    if status["enabled"] != true || status["sim_ready"] != true {
        return None;
    }
    let days = status["remaining_days"].as_i64();
    let delivery = status["last_notice"]["state"].as_str();
    let reason = match days {
        Some(days) if days <= 0 => "expired",
        Some(1..=15) => "due",
        _ if matches!(delivery, Some("failed" | "unknown")) => "reminder_failed",
        _ if status["pending_activity"].is_object() => "confirm_billing",
        _ => return None,
    };
    Some(
        json!({"kind":"prepaid","line":line,"reason":reason,"value":days,
        "at":status["last_notice"]["at"],"reference":status["effective_deadline"]}),
    )
}

fn notices(
    auth: &mut Auth,
    token: &str,
    line: u64,
    forwarding: Option<&crate::forwarding::Controller>,
) -> (Vec<Value>, Vec<&'static str>) {
    let (mut rows, mut unavailable) = (vec![], vec![]);
    match forwarding.map(|control| control.delivery_issues(auth)) {
        Some(Ok(issues)) => rows.extend(issues.into_iter().map(|issue| {
            json!({"kind":"delivery","reason":issue.state,"line":issue.line,"value":issue.count,
                "at":issue.latest_at,"reference":issue.latest_seq,"failure":issue.reason})
        })),
        Some(Err(_)) => unavailable.push("delivery"),
        None => {}
    }
    match crate::status_led::unread_missed() {
        Some(ids) if !ids.is_empty() => {
            // The call store has the time of a missed call the light reports.
            let at = auth
                .nas_missed(token, line, 0, 0)
                .ok()
                .and_then(|(rows, _)| rows.into_iter().find(|row| ids.contains(&row.0)))
                .and_then(|row| stored_time(&row.2));
            rows.push(json!({"kind":"missed_call","reason":"unread","line":line,
                "value":ids.len(),"at":at,"reference":null}));
        }
        Some(_) => {}
        None => unavailable.push("missed_call"),
    }
    match crate::prepaid::api_status(auth, token, forwarding) {
        Ok(status) => rows.extend(prepaid_notice(line, &status)),
        Err(_) => unavailable.push("prepaid"),
    }
    (rows, unavailable)
}

pub(crate) async fn authorized(
    auth: Arc<Mutex<Auth>>,
    forwarding: Option<crate::forwarding::Controller>,
    token: String,
    window_minutes: Option<u16>,
) -> Result<Value> {
    if !matches!(window_minutes, None | Some(60 | 360 | 1440)) {
        return Err(Error::InvalidInput);
    }
    let owner = auth
        .try_lock()
        .map_err(|_| Error::Busy)?
        .owner_session(&token)?;
    // Same path as the forwarding page, so both report the same state.
    let delivery = match &forwarding {
        Some(control) => {
            let command = AuthCommand::ForwardingStatus {
                token: token.clone(),
            };
            match control.request(auth.clone(), command).await {
                Ok(value) => Some(value),
                Err(Error::Busy) => return Err(Error::Busy),
                Err(_) => None,
            }
        }
        None => None,
    };
    tokio::task::spawn_blocking(move || {
        let system = crate::system_status::snapshot();
        let network = crate::network_diagnostics::snapshot().ok();
        let uptime = uptime().ok_or(Error::Io)?;
        let now = now_unix();
        let (view, notices, unavailable) = {
            let mut auth = auth.try_lock().map_err(|_| Error::Busy)?;
            if auth.owner_session(&token)? != owner {
                return Err(Error::Forbidden);
            }
            let view = auth.line_status(&token)?;
            let (rows, unavailable) = notices(&mut auth, &token, view.line.0, forwarding.as_ref());
            (view, rows, unavailable)
        };
        let report = crate::resilience::current();
        let monitor = monitor().try_lock().map_err(|_| Error::Busy)?;
        let mut checks = evaluate(
            &monitor,
            &Facts {
                now,
                uptime,
                line_status: view.status,
                system: &system,
                network: network.as_ref(),
                forwarding: delivery.as_ref(),
                has_status_light: ["green:wan", "green:wlan"]
                    .iter()
                    .any(|led| Path::new("/sys/class/leds").join(led).exists()),
            },
        );
        if let Some(h) = &report {
            for (key, id) in [
                ("boot", "boot_order"),
                ("storage", "emmc"),
                ("last_shutdown", "shutdown"),
                ("recovery", "self_heal"),
            ] {
                let reason = h[key].as_str().unwrap_or("unknown");
                let level = match reason {
                    "critical" => "critical",
                    "degraded" | "warning" | "slow" | "incomplete" | "backoff" => "warning",
                    "idle" | "ok" | "normal" => "ok",
                    "unknown" => "unknown",
                    _ => "info",
                };
                let mut row = check(id, "device", level, reason);
                row["value"] = h[match key {
                    "last_shutdown" => "shutdown_seconds",
                    "recovery" => "attempts",
                    "storage" => "io_errors",
                    _ => "age_seconds",
                }]
                .clone();
                checks.push(row);
            }
        }
        Ok(json!({
            "schema": 1,
            "system_health": report,
            "sampled_at": now,
            "clock_valid": now >= crate::opensource_notice::MIN_VALID_UNIX_SECS,
            "uptime_seconds": uptime,
            "last_sample_age_seconds": monitor.samples.back().map(|s| uptime.saturating_sub(s.at)),
            "firmware_epoch": system["firmware_epoch"],
            "line": view.line.0,
            "checks": checks,
            "notices": notices,
            "notices_unavailable": unavailable,
            "trend": window_minutes.map(|minutes| monitor.trend(uptime, u64::from(minutes) * 60)),
        }))
    })
    .await
    .map_err(|_| Error::Busy)?
}

#[cfg(test)]
#[path = "device_health_tests.rs"]
mod tests;
