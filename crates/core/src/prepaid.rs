// SPDX-License-Identifier: AGPL-3.0-only
//! Prepaid SIM activation countdown, per-SIM persistence, reset push, and daily
//! reminder scheduling. Keyed by device-local SimFingerprint (never roaming
//! network, IP, line_epoch, or raw ICCID). Only emits metadata-only notices
//! through existing forwarding targets; never sends SMS, dials, tops up, or
//! enables cellular data.
use rustsimhub_auth::{Auth, Error};
use rustsimhub_domain::LineEpoch;
use rustsimhub_policy::Scope;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const STATE_FILE: &str = "/var/lib/rustsimhub-core/state/prepaid-activation.json";
const MAX_SIMS: usize = 64;
const MAX_STORE_BYTES: usize = 262_144;
const MAX_SEEN_EVENTS: usize = 128;
const REMINDER_WINDOW_DAYS: i32 = 15;

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Mode {
    Days { days: u16 },
    Months { months: u8 },
    PlanExpiry,
}

impl Default for Mode {
    fn default() -> Self {
        Self::Days { days: 180 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoticeStatus {
    pub kind: String,
    pub at: i64,
    #[serde(default)]
    pub queued: bool,
    #[serde(default)]
    pub delivered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    // Local lookup only. Never return the outbox identifier in a status response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub alias: String,
    #[serde(default)]
    pub confirm_billing: bool,
    #[serde(default)]
    pub pending_activity: Option<(i64, String)>,
    #[serde(default)]
    pub mode: Mode,
    #[serde(default = "default_preset")]
    pub preset: String,
    #[serde(default)]
    pub last_activity_at: Option<i64>,
    #[serde(default)]
    pub last_activity_date: Option<String>,
    #[serde(default)]
    pub last_reason: Option<String>,
    #[serde(default)]
    pub plan_expiry_date: Option<String>,
    #[serde(default)]
    pub hard_deadline: Option<String>,
    #[serde(default = "default_tz")]
    pub timezone_offset_minutes: i16,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default = "default_action_hint")]
    pub action_hint: String,
    #[serde(default)]
    pub last_daily_reminder_date: Option<String>,
    #[serde(default)]
    pub seen_events: Vec<String>,
    #[serde(default)]
    pub pending_notices: Vec<OutboundNotice>,
    #[serde(default)]
    pub dropped_pending_notices: u64,
    #[serde(default)]
    pub last_notice: Option<NoticeStatus>,
}

fn default_preset() -> String {
    "180d".into()
}
fn default_tz() -> i16 {
    480
}
fn default_action_hint() -> String {
    "发送一条计费短信或拨打并接通一通非免费电话".into()
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            alias: String::new(),
            confirm_billing: false,
            pending_activity: None,
            mode: Mode::default(),
            preset: default_preset(),
            last_activity_at: None,
            last_activity_date: None,
            last_reason: None,
            plan_expiry_date: None,
            hard_deadline: None,
            timezone_offset_minutes: default_tz(),
            target_id: None,
            action_hint: default_action_hint(),
            last_daily_reminder_date: None,
            seen_events: Vec::new(),
            pending_notices: Vec::new(),
            dropped_pending_notices: 0,
            last_notice: None,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StoreFile {
    #[serde(default = "default_version")]
    pub format: u8,
    pub sims: BTreeMap<String, SimConfig>,
}

fn default_version() -> u8 {
    1
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboundNotice {
    pub target_id: String,
    pub dedup_key: String,
    pub title: String,
    pub text: String,
    pub event: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CivilDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl CivilDate {
    pub fn parse(s: &str) -> Option<Self> {
        let mut parts = s.split('-');
        let year: i32 = parts.next()?.parse().ok()?;
        let month: u8 = parts.next()?.parse().ok()?;
        let day: u8 = parts.next()?.parse().ok()?;
        if parts.next().is_some() || !(1970..=2100).contains(&year) || !(1..=12).contains(&month) {
            return None;
        }
        let max_day = days_in_month(year, month);
        if day < 1 || day > max_day {
            return None;
        }
        Some(Self { year, month, day })
    }
    pub fn format(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
    pub fn to_days(self) -> i64 {
        let y = self.year as i64 - if self.month <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = (y - era * 400) as u64;
        let m = self.month as u64;
        let d = self.day as u64;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe as i64 - 719468
    }
    pub fn from_days(z: i64) -> Self {
        let z = z + 719468;
        let era = if z >= 0 { z } else { z - 146096 } / 146097;
        let doe = (z - era * 146097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe as i64 + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
        Self {
            year,
            month: m as u8,
            day: d as u8,
        }
    }
    pub fn add_days(self, delta: i64) -> Self {
        Self::from_days(self.to_days() + delta)
    }
    pub fn add_months(self, months: u8) -> Self {
        let total = self.year * 12 + (self.month as i32 - 1) + months as i32;
        let year = total.div_euclid(12);
        let month = (total.rem_euclid(12) + 1) as u8;
        let day = self.day.min(days_in_month(year, month));
        Self { year, month, day }
    }
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}
fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

pub fn local_date(now_unix: i64, tz_offset_minutes: i16) -> CivilDate {
    let shifted = now_unix + (tz_offset_minutes as i64) * 60;
    CivilDate::from_days(shifted.div_euclid(86_400))
}

pub fn format_local_datetime(now_unix: i64, tz_offset_minutes: i16) -> String {
    let shifted = now_unix + (tz_offset_minutes as i64) * 60;
    let date = CivilDate::from_days(shifted.div_euclid(86_400));
    let secs = shifted.rem_euclid(86_400);
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let sign = if tz_offset_minutes >= 0 { '+' } else { '-' };
    let abs = tz_offset_minutes.unsigned_abs();
    format!(
        "{} {:02}:{:02} (UTC{}{:02}:{:02})",
        date.format(),
        h,
        m,
        sign,
        abs / 60,
        abs % 60
    )
}

pub fn sim_id_hex(fingerprint: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for byte in fingerprint {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn safe_card_label(cfg: &SimConfig, sim_id: &str) -> String {
    let alias = cfg.alias.trim();
    if !alias.is_empty() {
        alias.to_owned()
    } else {
        format!("SIM-{}", &sim_id[..6.min(sim_id.len())])
    }
}

fn reason_label(reason: &str) -> &'static str {
    match reason {
        "outbound_sms" => "主动短信发送成功",
        "outbound_call" => "主动外呼已接通",
        "confirmed_sms" => "已核对短信计费",
        "confirmed_call" => "已核对通话计费",
        "manual_reset" => "手动重新计时",
        "manual_date" => "手动录入有效日期",
        "plan_confirmed" => "手动确认新套餐截止日",
        _ => "状态更新",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Computed {
    pub status: &'static str,
    pub communication_deadline: Option<CivilDate>,
    pub effective_deadline: Option<CivilDate>,
    pub remaining_days: Option<i32>,
    pub next_reminder_date: Option<CivilDate>,
}

pub fn compute(cfg: &SimConfig, now_unix: i64) -> Computed {
    if !cfg.enabled {
        return Computed {
            status: "disabled",
            communication_deadline: None,
            effective_deadline: None,
            remaining_days: None,
            next_reminder_date: None,
        };
    }
    let today = local_date(now_unix, cfg.timezone_offset_minutes);
    let communication_deadline = match cfg.mode {
        Mode::Days { days } => cfg
            .last_activity_date
            .as_deref()
            .and_then(CivilDate::parse)
            .map(|d| d.add_days(days as i64)),
        Mode::Months { months } => cfg
            .last_activity_date
            .as_deref()
            .and_then(CivilDate::parse)
            .map(|d| d.add_months(months)),
        Mode::PlanExpiry => cfg.plan_expiry_date.as_deref().and_then(CivilDate::parse),
    };
    let hard = cfg.hard_deadline.as_deref().and_then(CivilDate::parse);
    let effective_deadline = match (communication_deadline, hard) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    let Some(deadline) = effective_deadline else {
        return Computed {
            status: "needs_setup",
            communication_deadline,
            effective_deadline: None,
            remaining_days: None,
            next_reminder_date: None,
        };
    };
    let remaining = (deadline.to_days() - today.to_days()) as i32;
    let status = if remaining <= 0 {
        "expired"
    } else if remaining <= REMINDER_WINDOW_DAYS {
        "warning"
    } else {
        "ok"
    };
    let window_start = deadline.add_days(-(REMINDER_WINDOW_DAYS as i64));
    let next_reminder_date = if remaining <= 0 {
        None
    } else if today < window_start {
        Some(window_start)
    } else if cfg.last_daily_reminder_date.as_deref() == Some(today.format().as_str()) {
        if remaining > 1 {
            Some(today.add_days(1))
        } else {
            None
        }
    } else {
        Some(today)
    };
    Computed {
        status,
        communication_deadline,
        effective_deadline: Some(deadline),
        remaining_days: Some(remaining),
        next_reminder_date,
    }
}

fn push_seen(cfg: &mut SimConfig, event_id: &str) -> bool {
    if cfg.seen_events.iter().any(|e| e == event_id) {
        return false;
    }
    cfg.seen_events.push(event_id.to_owned());
    if cfg.seen_events.len() > MAX_SEEN_EVENTS {
        let drop = cfg.seen_events.len() - MAX_SEEN_EVENTS;
        cfg.seen_events.drain(0..drop);
    }
    true
}

fn build_reset_notice(
    sim_id: &str,
    cfg: &SimConfig,
    reason: &str,
    event_key: &str,
    now_unix: i64,
) -> Option<OutboundNotice> {
    let target_id = cfg.target_id.as_deref()?.trim();
    if target_id.is_empty() {
        return None;
    }
    let view = compute(cfg, now_unix);
    let label = safe_card_label(cfg, sim_id);
    let when = format_local_datetime(now_unix, cfg.timezone_offset_minutes);
    let deadline = view
        .effective_deadline
        .map(CivilDate::format)
        .unwrap_or_else(|| "未设置".into());
    let next_rem = view
        .next_reminder_date
        .map(CivilDate::format)
        .unwrap_or_else(|| "无".into());
    let hard_note = match (view.communication_deadline, cfg.hard_deadline.as_deref()) {
        (Some(comm), Some(hard)) if comm.format() != hard => {
            format!(
                "（本地通信推算 {}，独立硬截止日 {} 未顺延）",
                comm.format(),
                hard
            )
        }
        _ => String::new(),
    };
    let text = format!(
        "卡别：{label}\n触发原因：{}\n重计时间：{when}\n新的预计截止日：{deadline}{hard_note}\n下次提醒日：{next_rem}",
        reason_label(reason)
    );
    Some(OutboundNotice {
        target_id: target_id.to_owned(),
        dedup_key: format!(
            "prepaid-reset:{}:{event_key}",
            &sim_id[..16.min(sim_id.len())]
        ),
        title: "预付费卡已重新计时".into(),
        text,
        event: "prepaid_activation_reset".into(),
    })
}

fn build_daily_notice(
    sim_id: &str,
    cfg: &SimConfig,
    today: CivilDate,
    deadline: CivilDate,
    remaining: i32,
) -> Option<OutboundNotice> {
    let target_id = cfg.target_id.as_deref()?.trim();
    if target_id.is_empty() {
        return None;
    }
    let label = safe_card_label(cfg, sim_id);
    let action = if cfg.action_hint.trim().is_empty() {
        default_action_hint()
    } else {
        cfg.action_hint.trim().to_owned()
    };
    let text = format!(
        "卡别：{label}\n剩余天数：{remaining} 天\n预计截止日：{}\n所需操作：{action}",
        deadline.format()
    );
    Some(OutboundNotice {
        target_id: target_id.to_owned(),
        dedup_key: format!(
            "prepaid-daily:{}:{}",
            &sim_id[..16.min(sim_id.len())],
            today.format()
        ),
        title: "预付费卡激活提醒".into(),
        text,
        event: "prepaid_activation_daily_reminder".into(),
    })
}

/// Apply a verified communication event (outbound SMS sent or outbound call answered).
/// Returns an optional reset push notice if the SIM is enabled and event is fresh & unseen.
pub fn apply_communication_event(
    store: &mut StoreFile,
    sim_id: &str,
    event_id: &str,
    reason: &str,
    now_unix: i64,
) -> Option<OutboundNotice> {
    let cfg = store.sims.get_mut(sim_id)?;
    if !cfg.enabled || matches!(cfg.mode, Mode::PlanExpiry) {
        return None;
    }
    if cfg.last_activity_at.is_some_and(|prev| now_unix < prev) {
        return None;
    }
    if !push_seen(cfg, event_id) {
        return None;
    }
    if cfg.confirm_billing {
        if cfg
            .pending_activity
            .as_ref()
            .is_none_or(|(at, _)| now_unix >= *at)
        {
            cfg.pending_activity = Some((now_unix, reason.to_owned()));
        }
        return None;
    }
    let today = local_date(now_unix, cfg.timezone_offset_minutes);
    cfg.last_activity_at = Some(now_unix);
    cfg.last_activity_date = Some(today.format());
    cfg.last_reason = Some(reason.to_owned());
    // Keep last_daily_reminder_date intact so a same-day reset never causes a
    // second daily reminder on the same local calendar day.
    build_reset_notice(sim_id, cfg, reason, event_id, now_unix)
}

// Confirm only the displayed activity. A later confirmation must not add
// extra days, or silently confirm a newer event seen in another tab.
fn confirm_activity(
    cfg: &mut SimConfig,
    expected: Option<&str>,
    now: i64,
) -> std::result::Result<(i64, &'static str), &'static str> {
    if !cfg.confirm_billing || matches!(cfg.mode, Mode::PlanExpiry) {
        return if expected.is_none() {
            Ok((now, "manual_reset"))
        } else {
            Err("mode_changed")
        };
    }
    match cfg.pending_activity.as_ref() {
        Some((at, kind)) if *at <= now && expected == Some(format!("{at}:{kind}").as_str()) => {
            let reason = match kind.as_str() {
                "outbound_sms" => "confirmed_sms",
                "outbound_call" => "confirmed_call",
                _ => return Err("activity_changed"),
            };
            let when = *at;
            cfg.pending_activity = None;
            Ok((when, reason))
        }
        None if expected == Some("manual") => Ok((now, "manual_reset")),
        _ => Err("activity_changed"),
    }
}

/// Apply a manual reset (or plan expiry confirmation) deduplicated by request_id.
#[cfg(test)]
pub(crate) fn apply_manual_reset(
    store: &mut StoreFile,
    sim_id: &str,
    request_id: &str,
    plan_expiry_date: Option<String>,
    now_unix: i64,
) -> std::result::Result<Option<OutboundNotice>, &'static str> {
    reset_checked(store, sim_id, request_id, plan_expiry_date, now_unix, None)
}

fn reset_checked(
    store: &mut StoreFile,
    sim_id: &str,
    request_id: &str,
    plan_expiry_date: Option<String>,
    now_unix: i64,
    confirmation: Option<&str>,
) -> std::result::Result<Option<OutboundNotice>, &'static str> {
    let cfg = store.sims.entry(sim_id.to_owned()).or_default();
    if !cfg.enabled {
        return Err("prepaid_disabled");
    }
    let event_id = format!("manual:{request_id}");
    if cfg.seen_events.contains(&event_id) {
        return Ok(None);
    }
    let confirmed_at = now_unix;
    let (now_unix, manual_reason) = confirm_activity(cfg, confirmation, now_unix)?;
    let reason = if matches!(cfg.mode, Mode::PlanExpiry) {
        let Some(ref exp) = plan_expiry_date else {
            return Err("plan_expiry_required");
        };
        if CivilDate::parse(exp).is_none() {
            return Err("invalid_date");
        }
        "plan_confirmed"
    } else {
        if let Some(ref exp) = plan_expiry_date {
            if CivilDate::parse(exp).is_none() {
                return Err("invalid_date");
            }
        }
        manual_reason
    };
    if !push_seen(cfg, &event_id) {
        return Ok(None);
    }
    if plan_expiry_date.is_some() {
        cfg.plan_expiry_date = plan_expiry_date;
    }
    let today = local_date(now_unix, cfg.timezone_offset_minutes);
    cfg.last_activity_at = Some(now_unix);
    cfg.last_activity_date = Some(today.format());
    cfg.last_reason = Some(reason.to_owned());
    Ok(build_reset_notice(
        sim_id,
        cfg,
        reason,
        &event_id,
        confirmed_at,
    ))
}

/// Evaluate whether the active SIM needs a daily reminder right now (15..=1 days left).
/// Never backfills past days; emits at most one reminder per local calendar day.
pub fn due_daily_reminder(
    store: &StoreFile,
    sim_id: &str,
    now_unix: i64,
) -> Option<(CivilDate, OutboundNotice)> {
    let cfg = store.sims.get(sim_id)?;
    if !cfg.enabled {
        return None;
    }
    let view = compute(cfg, now_unix);
    let remaining = view.remaining_days?;
    if !(1..=REMINDER_WINDOW_DAYS).contains(&remaining) {
        return None;
    }
    let deadline = view.effective_deadline?;
    let today = local_date(now_unix, cfg.timezone_offset_minutes);
    // A move to a western timezone, or a clock restored from before a power cut,
    // can put "today" one day behind the reminder that was already sent.
    let sent = cfg
        .last_daily_reminder_date
        .as_deref()
        .and_then(CivilDate::parse)
        .map(CivilDate::to_days);
    if sent.is_some_and(|sent| (0..=1).contains(&(sent - today.to_days()))) {
        return None;
    }
    let notice = build_daily_notice(sim_id, cfg, today, deadline, remaining)?;
    Some((today, notice))
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn load_file(path: &Path) -> Result<StoreFile> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(StoreFile {
                format: default_version(),
                ..StoreFile::default()
            })
        }
        Err(_) => return Err(Error::Io),
    };
    let m = file.metadata().map_err(|_| Error::Io)?;
    if !m.is_file() || m.nlink() != 1 || m.len() > MAX_STORE_BYTES as u64 {
        return Err(Error::Storage);
    }
    let mut bytes = Vec::new();
    file.take(MAX_STORE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Io)?;
    if bytes.len() as u64 != m.len() {
        return Err(Error::Storage);
    }
    let store: StoreFile = serde_json::from_slice(&bytes).map_err(|_| Error::Storage)?;
    // Format 0 was emitted by the original derived Default.
    if store.format > default_version() || store.sims.len() > MAX_SIMS {
        return Err(Error::Storage);
    }
    Ok(store)
}

fn save_file(path: &Path, store: &StoreFile) -> Result<()> {
    let parent = path.parent().ok_or(Error::Io)?;
    let bytes = serde_json::to_vec(store).map_err(|_| Error::Io)?;
    if bytes.len() > MAX_STORE_BYTES
        || store.sims.len() > MAX_SIMS
        || store.format > default_version()
    {
        return Err(Error::Storage);
    }
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| Error::Io)?;
    let name: String = nonce.iter().map(|v| format!("{v:02x}")).collect();
    let temp = parent.join(format!(".prepaid-{name}.pending"));
    let mut f = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temp)
        .map_err(|_| Error::Io)?;
    let write = f
        .set_permissions(fs::Permissions::from_mode(0o600))
        .and_then(|_| f.write_all(&bytes))
        .and_then(|_| f.sync_all())
        .and_then(|_| fs::rename(&temp, path));
    if write.is_err() {
        let _ = fs::remove_file(&temp);
        return Err(Error::Io);
    }
    let _ = fs::File::open(parent).and_then(|d| d.sync_all());
    Ok(())
}

/// A confirmed activity whose wall-clock time is not known yet.
#[derive(Clone)]
struct Undated {
    fingerprint: [u8; 32],
    event_id: String,
    reason: String,
    uptime: i64,
}
const MAX_UNDATED: usize = 32;

/// The board has no battery-backed clock. Until time sync finishes after a cold
/// boot, `now` can be years early. Dating an activity then would move the
/// deadline back, or drop the activity as older than the previous one.
fn clock_plausible(cfg: &SimConfig, now: i64) -> bool {
    let recorded = cfg
        .last_activity_at
        .max(cfg.last_notice.as_ref().map(|notice| notice.at));
    now >= crate::opensource_notice::MIN_VALID_UNIX_SECS && recorded.is_none_or(|at| now >= at)
}

fn uptime_seconds() -> Option<i64> {
    let text = fs::read_to_string("/proc/uptime").ok()?;
    text.split('.').next()?.parse().ok()
}

struct Runtime {
    // Memory only. After another power cut the earlier deadline still stands,
    // which reminds too soon rather than too late.
    undated: Vec<Undated>,
    swept: Option<(String, CivilDate)>,
    path: PathBuf,
    store: Option<StoreFile>,
    forwarding: Option<crate::forwarding::Controller>,
    auth: Option<Arc<Mutex<Auth>>>,
}

impl Runtime {
    // A failed read must not authorize a later write from an empty snapshot.
    // Keep the error retryable without restarting the device.
    fn store(&mut self) -> Result<&StoreFile> {
        if self.store.is_none() {
            self.store = Some(load_file(&self.path)?);
        }
        self.store.as_ref().ok_or(Error::Storage)
    }
    fn commit(&mut self, next: StoreFile) -> Result<()> {
        save_file(&self.path, &next)?;
        // Opting out or switching to a fixed expiry must retire this card's
        // held events even if the owner turns the countdown back on before
        // time sync. A failed save leaves both the clock and the queue intact.
        self.undated.retain(|event| {
            next.sims
                .get(&sim_id_hex(&event.fingerprint))
                .is_some_and(|cfg| {
                    cfg.enabled
                        && !matches!(cfg.mode, Mode::PlanExpiry)
                        && !cfg.seen_events.contains(&event.event_id)
                })
        });
        self.store = Some(next);
        Ok(())
    }
    /// Returns true if the activity must wait for a usable clock.
    fn hold_undated(&mut self, event: Undated, now: i64) -> Result<bool> {
        let sim_id = sim_id_hex(&event.fingerprint);
        let waiting = self.store()?.sims.get(&sim_id).is_some_and(|cfg| {
            cfg.enabled
                && !matches!(cfg.mode, Mode::PlanExpiry)
                && !cfg.seen_events.contains(&event.event_id)
                && !clock_plausible(cfg, now)
        });
        if waiting
            && !self
                .undated
                .iter()
                .any(|e| e.fingerprint == event.fingerprint && e.event_id == event.event_id)
        {
            if self.undated.len() == MAX_UNDATED {
                self.undated.remove(0);
            }
            self.undated.push(event);
        }
        Ok(waiting)
    }
    /// Take the held activities that can be dated now, with their real times.
    fn dated(&mut self, now: i64, uptime: i64) -> Vec<(Undated, i64)> {
        let mut ready = vec![];
        for event in std::mem::take(&mut self.undated) {
            let at = now.saturating_sub(uptime.saturating_sub(event.uptime).max(0));
            let sim_id = sim_id_hex(&event.fingerprint);
            match self.store().map(|store| store.sims.get(&sim_id).cloned()) {
                Ok(Some(cfg)) if clock_plausible(&cfg, at) => ready.push((event, at)),
                Ok(None) => {}
                _ => self.undated.push(event),
            }
        }
        ready
    }
    // Apply under the same lock that removed the event. An owner edit cannot
    // interleave and resurrect a disabled card's event. The normal scheduler
    // delivers the durable pending notice only for the active SIM.
    fn apply_dated(&mut self, now: i64, uptime: i64) {
        for (event, at) in self.dated(now, uptime) {
            let id = sim_id_hex(&event.fingerprint);
            if self
                .record_activity(&id, &event.event_id, &event.reason, at)
                .is_err()
            {
                self.undated.push(event);
            }
        }
    }

    fn edit_sim(&mut self, sim_id: &str, change: impl FnOnce(&mut SimConfig)) -> Result<()> {
        let mut next = self.store()?.clone();
        let cfg = next.sims.get_mut(sim_id).ok_or(Error::Storage)?;
        change(cfg);
        self.commit(next)
    }
    fn process_due(
        &mut self,
        sim_id: &str,
        now: i64,
        mut send: impl FnMut(&OutboundNotice) -> NoticeStatus,
    ) -> Result<()> {
        let store = self.store()?;
        let Some(cfg) = store.sims.get(sim_id) else {
            return Ok(());
        };
        if !cfg.enabled {
            return Ok(());
        }
        let daily = due_daily_reminder(store, sim_id, now);
        if cfg.pending_notices.is_empty() && daily.is_none() {
            return Ok(());
        }
        let mut next = store.clone();
        let current = next.sims.get_mut(sim_id).ok_or(Error::Storage)?;
        let mut succeeded = std::collections::HashSet::new();
        let mut last = None;
        for notice in &cfg.pending_notices {
            if Some(notice.target_id.as_str()) != cfg.target_id.as_deref() {
                succeeded.insert(notice.dedup_key.clone());
                continue;
            }
            let st = send(notice);
            if st.queued {
                succeeded.insert(notice.dedup_key.clone());
            }
            last = Some(st);
        }
        reconcile_pending_notices(current, &succeeded, last);
        if let Some((today, notice)) = daily {
            let status = send(&notice);
            if status.queued {
                current.last_daily_reminder_date = Some(today.format());
            }
            current.last_notice = Some(status);
        }
        // An unavailable channel can fail every minute. Keep retrying, but
        // persist a repeated failure only once per local day. Only reuse the
        // timestamp if all other fields (including pending work) match.
        if let (Some(before), Some(after)) = (&cfg.last_notice, &mut current.last_notice) {
            let tz = cfg.timezone_offset_minutes;
            if !after.queued
                && !after.delivered
                && after.error.is_some()
                && after.at >= before.at
                && local_date(after.at, tz) == local_date(before.at, tz)
            {
                let attempted = after.at;
                after.at = before.at;
                if current == cfg {
                    return Ok(());
                }
                if let Some(status) = &mut current.last_notice {
                    status.at = attempted;
                }
            }
        }
        if current != cfg {
            self.commit(next)?;
        }
        Ok(())
    }
    fn record_activity(
        &mut self,
        sim_id: &str,
        event_id: &str,
        reason: &str,
        now: i64,
    ) -> Result<Option<OutboundNotice>> {
        let store = self.store()?;
        let Some(cfg) = store.sims.get(sim_id) else {
            return Ok(None);
        };
        if !cfg.enabled || matches!(cfg.mode, Mode::PlanExpiry) {
            return Ok(None);
        }
        let mut next = store.clone();
        let notice = apply_communication_event(&mut next, sim_id, event_id, reason, now);
        if next.sims[sim_id] != *cfg {
            stage_reset(&mut next, sim_id, notice.as_ref())?;
            self.commit(next)?;
        }
        Ok(notice)
    }
}

static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();

fn runtime() -> &'static Mutex<Runtime> {
    RUNTIME.get_or_init(|| {
        let path = PathBuf::from(STATE_FILE);
        Mutex::new(Runtime {
            undated: vec![],
            swept: None,
            path,
            store: None,
            forwarding: None,
            auth: None,
        })
    })
}

pub fn attach(auth: Arc<Mutex<Auth>>, forwarding: Option<crate::forwarding::Controller>) {
    if let Ok(mut rt) = runtime().lock() {
        rt.auth = Some(auth);
        rt.forwarding = forwarding;
    }
}

fn deliver_notice(
    forwarding: Option<&crate::forwarding::Controller>,
    auth: Option<&Auth>,
    line: LineEpoch,
    notice: &OutboundNotice,
    at: i64,
) -> NoticeStatus {
    let (Some(fw), Some(auth)) = (forwarding, auth) else {
        return NoticeStatus {
            kind: notice.event.clone(),
            at,
            queued: false,
            delivered: false,
            receipt_id: None,
            error: Some("forwarding_unavailable".into()),
        };
    };
    match fw.enqueue_prepaid_notice(
        auth,
        &notice.target_id,
        &notice.dedup_key,
        line,
        &notice.title,
        &notice.text,
        &notice.event,
    ) {
        Ok(id) => NoticeStatus {
            kind: notice.event.clone(),
            at,
            queued: true,
            delivered: false,
            receipt_id: Some(id),
            error: None,
        },
        Err(err) => NoticeStatus {
            kind: notice.event.clone(),
            at,
            queued: false,
            delivered: false,
            receipt_id: None,
            error: Some(err.into()),
        },
    }
}

fn queue_pending_notice(cfg: &mut SimConfig, notice: OutboundNotice) -> bool {
    if !cfg
        .pending_notices
        .iter()
        .any(|n| n.dedup_key == notice.dedup_key)
    {
        cfg.pending_notices.push(notice);
        if cfg.pending_notices.len() > 8 {
            let drop = cfg.pending_notices.len() - 8;
            cfg.pending_notices.drain(0..drop);
            cfg.dropped_pending_notices = cfg.dropped_pending_notices.saturating_add(drop as u64);
            return true;
        }
    }
    false
}

fn reconcile_pending_notices(
    cfg: &mut SimConfig,
    succeeded_keys: &std::collections::HashSet<String>,
    last_status: Option<NoticeStatus>,
) {
    if !cfg.enabled {
        cfg.pending_notices.clear();
        cfg.dropped_pending_notices = 0;
        return;
    }
    cfg.pending_notices
        .retain(|n| !succeeded_keys.contains(&n.dedup_key));
    if let Some(mut st) = last_status {
        if cfg.dropped_pending_notices > 0 && st.error.is_none() {
            st.error = Some("pending_notice_backlog_overflow".into());
        }
        cfg.last_notice = Some(st);
    }
}

fn daily_prefix(sim_id: &str) -> String {
    format!("prepaid-daily:{}:", &sim_id[..16.min(sim_id.len())])
}

fn reset_prefix(sim_id: &str) -> String {
    format!("prepaid-reset:{}:", &sim_id[..16.min(sim_id.len())])
}

pub(crate) fn configure_notice_cancellation(
    previous: Option<&SimConfig>,
    next: &SimConfig,
    now: i64,
) -> (bool, bool, bool) {
    let clear_state =
        !next.enabled || previous.is_some_and(|prev| prev.target_id != next.target_id);
    let cancel_daily = clear_state || compute(next, now).status != "warning";
    let cancel_reset = clear_state;
    (clear_state, cancel_daily, cancel_reset)
}

pub fn record_outbound_sms(fingerprint: [u8; 32], line: LineEpoch, op_id: &str) {
    record_outbound(fingerprint, line, &format!("sms:{op_id}"), "outbound_sms");
}

pub fn record_outbound_call_answered(fingerprint: [u8; 32], line: LineEpoch, call_id: &str) {
    record_outbound(
        fingerprint,
        line,
        &format!("call:{call_id}"),
        "outbound_call",
    );
}

fn active_card(auth: &Auth, line: LineEpoch, fingerprint: [u8; 32]) -> bool {
    matches!(
        auth.current_sim_fingerprint(),
        Ok((current, status, Some(card))) if current == line && status == "ready" && card == fingerprint
    )
}

fn record_outbound(fingerprint: [u8; 32], line: LineEpoch, event_id: &str, reason: &str) {
    let now = now_unix();
    if let (Some(uptime), Ok(mut rt)) = (uptime_seconds(), runtime().lock()) {
        let event = Undated {
            fingerprint,
            event_id: event_id.to_owned(),
            reason: reason.to_owned(),
            uptime,
        };
        if rt.hold_undated(event, now) == Ok(true) {
            return;
        }
    }
    record_outbound_at(fingerprint, line, event_id, reason, now);
}

fn record_outbound_at(
    fingerprint: [u8; 32],
    line: LineEpoch,
    event_id: &str,
    reason: &str,
    now: i64,
) {
    let sim_id = sim_id_hex(&fingerprint);
    let (notice, fw, auth_arc) = {
        let Ok(mut rt) = runtime().lock() else {
            return;
        };
        let Ok(notice) = rt.record_activity(&sim_id, event_id, reason, now) else {
            eprintln!("prepaid activity could not be persisted");
            return;
        };
        (notice, rt.forwarding.clone(), rt.auth.clone())
    };
    let Some(notice) = notice else {
        return;
    };
    let auth = auth_arc.as_ref().and_then(|arc| arc.try_lock().ok());
    let Ok(mut rt) = runtime().lock() else {
        return;
    };
    if !rt
        .store()
        .ok()
        .and_then(|s| s.sims.get(&sim_id))
        .is_some_and(|cfg| cfg.enabled && cfg.target_id.as_deref() == Some(&notice.target_id))
    {
        return;
    }
    let Some(active) = auth
        .as_deref()
        .filter(|auth| active_card(auth, line, fingerprint))
    else {
        // The reset and its pending notice are already durable. Retry only
        // when this SIM is active and the owner still allows this target.
        return;
    };
    if let Some(f) = fw.as_ref() {
        f.cancel_prepaid_notices(active, &daily_prefix(&sim_id));
    }
    let status = deliver_notice(fw.as_ref(), Some(active), line, &notice, now);
    if rt
        .edit_sim(&sim_id, |cfg| record_notice_result(cfg, notice, status))
        .is_err()
    {
        eprintln!("prepaid notice status could not be persisted");
    }
}

// Persist the reset and the retry intent together. The forwarding queue
// deduplicates the same key if the process exits after enqueueing.
fn stage_reset(store: &mut StoreFile, sim_id: &str, notice: Option<&OutboundNotice>) -> Result<()> {
    if let Some(notice) = notice {
        let cfg = store.sims.get_mut(sim_id).ok_or(Error::Storage)?;
        queue_pending_notice(cfg, notice.clone());
    }
    Ok(())
}

fn record_notice_result(cfg: &mut SimConfig, notice: OutboundNotice, mut status: NoticeStatus) {
    if !cfg.enabled || cfg.target_id.as_deref() != Some(&notice.target_id) {
        return;
    }
    if status.queued {
        cfg.pending_notices
            .retain(|item| item.dedup_key != notice.dedup_key);
    }
    if cfg.dropped_pending_notices > 0 && status.error.is_none() {
        status.error = Some("pending_notice_backlog_overflow".into());
    }
    cfg.last_notice = Some(status);
}

fn status_json(
    sim_id: Option<&str>,
    line_status: &str,
    cfg: &SimConfig,
    now: i64,
    auth: &Auth,
    forwarding: Option<&crate::forwarding::Controller>,
) -> Value {
    use rustsimhub_forwarder::State;
    let prefix = sim_id.and_then(|id| match cfg.last_notice.as_ref()?.kind.as_str() {
        "prepaid_activation_daily_reminder" => Some(daily_prefix(id)),
        "prepaid_activation_reset" => Some(reset_prefix(id)),
        _ => None,
    });
    let lookup = cfg
        .last_notice
        .as_ref()
        .filter(|n| n.queued && !n.delivered)
        .and_then(|n| {
            Some((
                n.receipt_id.as_deref()?,
                cfg.target_id.as_deref()?,
                prefix.as_deref()?,
            ))
        });
    let snapshot = forwarding
        .map(|f| f.notice_snapshot(auth, lookup))
        .unwrap_or_default();
    let last = cfg.last_notice.as_ref().map(|notice| {
        let state = if notice.delivered {
            "confirmed"
        } else if !notice.queued {
            "not_queued"
        } else {
            match snapshot.state {
                Some(State::Queued) => "queued",
                Some(State::InFlight) => "in_flight",
                Some(State::Confirmed) => "confirmed",
                Some(State::Failed) => "failed",
                Some(State::Unknown) => "unknown",
                Some(State::Cancelled) => "cancelled",
                None => "unavailable",
            }
        };
        let mut value = json!({
            "kind":notice.kind, "at":notice.at, "state":state,
            "queued":matches!(state,"queued"|"in_flight"),
            "delivered":state=="confirmed",
        });
        if let Some(error) = &notice.error {
            value["error"] = json!(error);
        }
        value
    });
    let view = compute(cfg, now);
    let mode_str = match cfg.mode {
        Mode::Days { .. } => "days",
        Mode::Months { .. } => "months",
        Mode::PlanExpiry => "plan_expiry",
    };
    let days = match cfg.mode {
        Mode::Days { days } => Some(days),
        _ => None,
    };
    let months = match cfg.mode {
        Mode::Months { months } => Some(months),
        _ => None,
    };
    let short_sim = sim_id.map(|s| s[..8.min(s.len())].to_owned());
    json!({
        "available": true,
        "sim_ready": sim_id.is_some() && line_status == "ready",
        "sim_tag": short_sim,
        "enabled": cfg.enabled,
        "alias": cfg.alias,
        "confirm_billing": cfg.confirm_billing,
        "pending_activity": cfg.pending_activity.as_ref().map(|(at, kind)| json!({
            "reference":format!("{at}:{kind}"), "when":format_local_datetime(*at, cfg.timezone_offset_minutes),
            "label":reason_label(kind)
        })),
        "mode": mode_str,
        "days": days,
        "months": months,
        "preset": cfg.preset,
        "status": view.status,
        "remaining_days": view.remaining_days,
        "communication_deadline": view.communication_deadline.map(CivilDate::format),
        "effective_deadline": view.effective_deadline.map(CivilDate::format),
        "hard_deadline": cfg.hard_deadline,
        "plan_expiry_date": cfg.plan_expiry_date,
        "next_reminder_date": view.next_reminder_date.map(CivilDate::format),
        "last_activity_at": cfg.last_activity_at,
        "last_activity_date": cfg.last_activity_date,
        "last_reason": cfg.last_reason,
        "last_reason_label": cfg.last_reason.as_deref().map(reason_label),
        "timezone_offset_minutes": cfg.timezone_offset_minutes,
        "target_id": cfg.target_id,
        "action_hint": cfg.action_hint,
        "pending_notices_count": cfg.pending_notices.len(),
        "dropped_pending_notices": cfg.dropped_pending_notices,
        "last_notice": last,
        "forwarding_enabled": snapshot.enabled,
        "forwarding_available": snapshot.available,
        "targets": snapshot.targets.iter().map(|(id, kind)| json!({"id": id, "kind": kind})).collect::<Vec<_>>(),
    })
}

pub fn api_status(
    auth: &mut Auth,
    token: &str,
    forwarding: Option<&crate::forwarding::Controller>,
) -> Result<Value> {
    auth.authorize(token, Scope::StatusRead)?;
    let (_, line_status, fp) = auth.current_sim_fingerprint()?;
    let sim_id = fp.as_ref().map(sim_id_hex);
    let mut rt = runtime().lock().map_err(|_| Error::Busy)?;
    let store = rt.store()?;
    let cfg = sim_id
        .as_deref()
        .and_then(|id| store.sims.get(id))
        .cloned()
        .unwrap_or_default();
    drop(rt);
    Ok(status_json(
        sim_id.as_deref(),
        &line_status,
        &cfg,
        now_unix(),
        auth,
        forwarding,
    ))
}

pub fn api_configure(
    auth: &mut Auth,
    token: &str,
    forwarding: Option<&crate::forwarding::Controller>,
    input: Value,
) -> Result<Value> {
    auth.authorize(token, Scope::NetworkManage)?;
    let (line, line_status, fp) = auth.current_sim_fingerprint()?;
    let Some(fp) = fp else {
        return Err(Error::Forbidden);
    };
    if line_status != "ready" {
        return Err(Error::Forbidden);
    }
    let sim_id = sim_id_hex(&fp);
    let current_tag = &sim_id[..8.min(sim_id.len())];
    let obj = input.as_object().ok_or(Error::InvalidInput)?;
    if obj.get("expected_sim_tag").and_then(Value::as_str) != Some(current_tag) {
        return Err(Error::Forbidden);
    }
    let mut rt = runtime().lock().map_err(|_| Error::Busy)?;
    let store = rt.store()?;
    if store.sims.len() >= MAX_SIMS && !store.sims.contains_key(&sim_id) {
        return Err(Error::Busy);
    }
    let mut next_cfg = store.sims.get(&sim_id).cloned().unwrap_or_default();
    if let Some(strict) = obj.get("confirm_billing") {
        next_cfg.confirm_billing = strict.as_bool().ok_or(Error::InvalidInput)?;
    }
    if let Some(enabled) = obj.get("enabled") {
        next_cfg.enabled = enabled.as_bool().ok_or(Error::InvalidInput)?;
    }
    if let Some(alias) = obj.get("alias").and_then(Value::as_str) {
        let trimmed = alias.trim();
        if trimmed.len() > 48 || trimmed.chars().any(char::is_control) {
            return Err(Error::InvalidInput);
        }
        next_cfg.alias = trimmed.to_owned();
    }
    if let Some(preset) = obj.get("preset").and_then(Value::as_str) {
        if !matches!(
            preset,
            "custom" | "180d" | "6m" | "clubsim_365d" | "vodafone_easy_180d"
        ) {
            return Err(Error::InvalidInput);
        }
        next_cfg.preset = preset.to_owned();
    }
    if let Some(mode) = obj.get("mode") {
        let mode = mode.as_str().ok_or(Error::InvalidInput)?;
        next_cfg.mode = match mode {
            "days" => {
                let d = obj
                    .get("days")
                    .and_then(Value::as_u64)
                    .ok_or(Error::InvalidInput)?;
                if !(1..=3650).contains(&d) {
                    return Err(Error::InvalidInput);
                }
                Mode::Days { days: d as u16 }
            }
            "months" => {
                let m = obj
                    .get("months")
                    .and_then(Value::as_u64)
                    .ok_or(Error::InvalidInput)?;
                if !(1..=60).contains(&m) {
                    return Err(Error::InvalidInput);
                }
                Mode::Months { months: m as u8 }
            }
            "plan_expiry" => Mode::PlanExpiry,
            _ => return Err(Error::InvalidInput),
        };
    }
    if let Some(val) = obj.get("last_activity_date") {
        if val.is_null() || val.as_str() == Some("") {
            next_cfg.last_activity_date = None;
            next_cfg.last_activity_at = None;
            next_cfg.last_reason = None;
        } else if let Some(s) = val.as_str() {
            if CivilDate::parse(s).is_none() {
                return Err(Error::InvalidInput);
            }
            if next_cfg.last_activity_date.as_deref() != Some(s) {
                next_cfg.last_activity_date = Some(s.to_owned());
                next_cfg.last_activity_at = None;
                next_cfg.last_reason = Some("manual_date".into());
            }
        } else {
            return Err(Error::InvalidInput);
        }
    }
    if let Some(val) = obj.get("plan_expiry_date") {
        if val.is_null() || val.as_str() == Some("") {
            next_cfg.plan_expiry_date = None;
        } else if let Some(s) = val.as_str() {
            if CivilDate::parse(s).is_none() {
                return Err(Error::InvalidInput);
            }
            next_cfg.plan_expiry_date = Some(s.to_owned());
        } else {
            return Err(Error::InvalidInput);
        }
    }
    if let Some(val) = obj.get("hard_deadline") {
        if val.is_null() || val.as_str() == Some("") {
            next_cfg.hard_deadline = None;
        } else if let Some(s) = val.as_str() {
            if CivilDate::parse(s).is_none() {
                return Err(Error::InvalidInput);
            }
            next_cfg.hard_deadline = Some(s.to_owned());
        } else {
            return Err(Error::InvalidInput);
        }
    }
    if let Some(value) = obj.get("timezone_offset_minutes") {
        let tz = value.as_i64().ok_or(Error::InvalidInput)?;
        if !(-720..=840).contains(&tz) {
            return Err(Error::InvalidInput);
        }
        next_cfg.timezone_offset_minutes = tz as i16;
    }
    if let Some(val) = obj.get("target_id") {
        if val.is_null() || val.as_str() == Some("") {
            next_cfg.target_id = None;
        } else if let Some(s) = val.as_str() {
            if s.len() != 36 || !s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
                return Err(Error::InvalidInput);
            }
            next_cfg.target_id = Some(s.to_owned());
        } else {
            return Err(Error::InvalidInput);
        }
    }
    if let Some(hint) = obj.get("action_hint").and_then(Value::as_str) {
        let trimmed = hint.trim();
        if trimmed.len() > 160 || trimmed.chars().any(char::is_control) {
            return Err(Error::InvalidInput);
        }
        next_cfg.action_hint = trimmed.to_owned();
    }
    if !next_cfg.enabled
        || !next_cfg.confirm_billing
        || matches!(next_cfg.mode, Mode::PlanExpiry)
        || store
            .sims
            .get(&sim_id)
            .is_some_and(|old| old.last_activity_date != next_cfg.last_activity_date)
    {
        next_cfg.pending_activity = None;
    }
    let now = now_unix();
    let (clear_state, cancel_daily, cancel_reset) =
        configure_notice_cancellation(store.sims.get(&sim_id), &next_cfg, now);
    if clear_state {
        next_cfg.last_notice = None;
        next_cfg.pending_notices.clear();
        next_cfg.dropped_pending_notices = 0;
    }
    let mut staged = store.clone();
    staged.sims.insert(sim_id.clone(), next_cfg.clone());
    if !active_card(auth, line, fp) {
        return Err(Error::Forbidden);
    }
    // Keep the old target until cancellation succeeds. Otherwise a retry
    // after a busy queue would no longer detect the target change.
    if cancel_daily {
        if let Some(f) = forwarding {
            f.cancel_prepaid_config_notices(
                auth,
                &daily_prefix(&sim_id),
                cancel_reset.then(|| reset_prefix(&sim_id)).as_deref(),
            )?;
        }
    }
    rt.commit(staged)?;
    drop(rt);
    Ok(status_json(
        Some(&sim_id),
        &line_status,
        &next_cfg,
        now,
        auth,
        forwarding,
    ))
}

pub fn api_reset(
    auth: &mut Auth,
    token: &str,
    forwarding: Option<&crate::forwarding::Controller>,
    request_id: String,
    plan_expiry_date: Option<String>,
    expected_sim_tag: Option<String>,
    confirmation: Option<String>,
) -> Result<Value> {
    auth.authorize(token, Scope::NetworkManage)?;
    let (line, line_status, fp) = auth.current_sim_fingerprint()?;
    let Some(fp) = fp else {
        return Err(Error::Forbidden);
    };
    if line_status != "ready" {
        return Err(Error::Forbidden);
    }
    let sim_id = sim_id_hex(&fp);
    let current_tag = &sim_id[..8.min(sim_id.len())];
    if expected_sim_tag.as_deref() != Some(current_tag) {
        return Err(Error::Forbidden);
    }
    let now = now_unix();
    let (notice, changed) = {
        let mut rt = runtime().lock().map_err(|_| Error::Busy)?;
        let original = rt.store()?;
        let mut staged = original.clone();
        let notice = reset_checked(
            &mut staged,
            &sim_id,
            &request_id,
            plan_expiry_date,
            now,
            confirmation.as_deref(),
        )
        .map_err(|_| Error::InvalidInput)?;
        let changed = staged.sims.get(&sim_id) != original.sims.get(&sim_id);
        if changed {
            if !active_card(auth, line, fp) {
                return Err(Error::Forbidden);
            }
            stage_reset(&mut staged, &sim_id, notice.as_ref())?;
            rt.commit(staged)?;
        }
        (notice, changed)
    };
    if changed {
        if let Some(f) = forwarding {
            f.cancel_prepaid_notices(auth, &daily_prefix(&sim_id));
        }
    }
    if let Some(notice) = notice.filter(|_| active_card(auth, line, fp)) {
        let status = deliver_notice(forwarding, Some(auth), line, &notice, now);
        let mut rt = runtime().lock().map_err(|_| Error::Busy)?;
        rt.edit_sim(&sim_id, |cfg| record_notice_result(cfg, notice, status))?;
    }
    let mut rt = runtime().lock().map_err(|_| Error::Busy)?;
    let cfg = rt.store()?.sims.get(&sim_id).cloned().unwrap_or_default();
    Ok(status_json(
        Some(&sim_id),
        &line_status,
        &cfg,
        now,
        auth,
        forwarding,
    ))
}

/// Device-side background daily reminder scheduler (runs even when browser is closed).
pub async fn run(
    store: rustsimhub_storage::Handle,
    auth: Arc<Mutex<Auth>>,
    forwarding: Option<crate::forwarding::Controller>,
) {
    attach(auth.clone(), forwarding.clone());
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        let h = store.clone();
        let a = auth.clone();
        let fw = forwarding.clone();
        let _ = tokio::task::spawn_blocking(move || process_tick(&h, &a, fw.as_ref())).await;
    }
}

fn process_tick(
    store: &rustsimhub_storage::Handle,
    auth: &Mutex<Auth>,
    forwarding: Option<&crate::forwarding::Controller>,
) {
    if let (Some(uptime), Ok(mut rt)) = (uptime_seconds(), runtime().lock()) {
        if !rt.undated.is_empty() {
            rt.apply_dated(now_unix(), uptime);
        }
    }
    remind_at(runtime(), store, auth, forwarding, now_unix());
}

fn remind_at(
    runtime: &Mutex<Runtime>,
    store: &rustsimhub_storage::Handle,
    auth: &Mutex<Auth>,
    forwarding: Option<&crate::forwarding::Controller>,
    now: i64,
) {
    let Ok((line, status, Some(fp))) = store.current_sim_fingerprint() else {
        return;
    };
    if status != "ready" {
        return;
    }
    let sim_id = sim_id_hex(&fp);
    // The queue write uses the same lock order as an owner edit. Never send
    // a snapshot taken before a disable, target change or SIM replacement.
    let Ok(guard) = auth.try_lock() else {
        return;
    };
    let Ok(mut rt) = runtime.lock() else {
        return;
    };
    let Ok(snapshot) = rt.store() else {
        return;
    };
    let Some(cfg) = snapshot.sims.get(&sim_id) else {
        return;
    };
    if !cfg.enabled {
        return;
    }
    // Reminders that waited in the queue through an outage are stale once the
    // day changes. Withdraw them before queueing today's, and after expiry.
    let today = local_date(now, cfg.timezone_offset_minutes);
    let sweep = cfg.last_daily_reminder_date.is_some()
        && cfg.last_daily_reminder_date.as_deref() != Some(today.format().as_str())
        && rt.swept.as_ref() != Some(&(sim_id.clone(), today));
    if sweep {
        if !active_card(&guard, line, fp) {
            return;
        }
        if let Some(f) = forwarding {
            let prefix = daily_prefix(&sim_id);
            if f.cancel_prepaid_config_notices(&guard, &prefix, None) == Err(Error::Busy) {
                return; // Retry on the next tick, before today's reminder.
            }
        }
        rt.swept = Some((sim_id.clone(), today));
    }
    let Ok(snapshot) = rt.store() else {
        return;
    };
    let Some(cfg) = snapshot.sims.get(&sim_id) else {
        return;
    };
    if cfg.pending_notices.is_empty() && due_daily_reminder(snapshot, &sim_id, now).is_none() {
        return;
    }
    if !active_card(&guard, line, fp) {
        return;
    }
    if !cfg.pending_notices.is_empty()
        && due_daily_reminder(snapshot, &sim_id, now).is_none()
        && compute(cfg, now).status != "warning"
    {
        if let Some(f) = forwarding {
            f.cancel_prepaid_notices(&guard, &daily_prefix(&sim_id));
        }
    }
    if rt
        .process_due(&sim_id, now, |notice| {
            deliver_notice(forwarding, Some(&guard), line, notice, now)
        })
        .is_err()
    {
        eprintln!("prepaid reminder status could not be persisted");
    }
}

/// Run the scheduler at chosen times against a real queue.
#[cfg(test)]
pub(crate) struct TestScheduler(Mutex<Runtime>);
#[cfg(test)]
impl TestScheduler {
    pub(crate) fn new(path: &Path, sim_id: &str, cfg: SimConfig) -> Self {
        let mut rt = Runtime {
            undated: vec![],
            swept: None,
            path: path.to_owned(),
            store: None,
            auth: None,
            forwarding: None,
        };
        let mut store = StoreFile::default();
        store.sims.insert(sim_id.into(), cfg);
        rt.commit(store).unwrap();
        Self(Mutex::new(rt))
    }
    pub(crate) fn tick(
        &self,
        store: &rustsimhub_storage::Handle,
        auth: &Mutex<Auth>,
        forwarding: &crate::forwarding::Controller,
        now: i64,
    ) {
        remind_at(&self.0, store, auth, Some(forwarding), now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(year: i32, month: u8, day: u8, hour: i64) -> i64 {
        CivilDate { year, month, day }.to_days() * 86_400 + hour * 3600
    }

    fn enabled_sim(days: u16, start_date: &str, tz: i16) -> SimConfig {
        SimConfig {
            enabled: true,
            alias: "港卡-Club".into(),
            mode: Mode::Days { days },
            last_activity_date: Some(start_date.into()),
            last_activity_at: Some(ts(2026, 1, 1, 0)),
            timezone_offset_minutes: tz,
            target_id: Some("11111111-1111-4111-8111-111111111111".into()),
            ..SimConfig::default()
        }
    }

    #[test]
    fn billing_confirmation_preserves_deadline_until_verified_and_uses_event_date() {
        let mut store = StoreFile::default();
        let legacy: SimConfig = serde_json::from_str("{}").unwrap();
        assert!(!legacy.confirm_billing);
        let mut cfg = enabled_sim(180, "2026-01-01", 480);
        cfg.confirm_billing = true;
        let before = cfg.last_activity_date.clone();
        store.sims.insert("a".into(), cfg);
        let at = ts(2026, 6, 20, 23);
        assert!(apply_communication_event(&mut store, "a", "sms:x", "outbound_sms", at).is_none());
        let mut store: StoreFile =
            serde_json::from_slice(&serde_json::to_vec(&store).unwrap()).unwrap();
        assert_eq!(store.sims["a"].last_activity_date, before);
        assert!(due_daily_reminder(&store, "a", at).is_some());
        assert!(reset_checked(&mut store, "a", "x", None, at, None).is_err());
        let next = at + 10;
        apply_communication_event(&mut store, "a", "call:y", "outbound_call", next);
        let stale = format!("{at}:outbound_sms");
        assert!(reset_checked(&mut store, "a", "x", None, next, Some(&stale)).is_err());
        let proof = format!("{next}:outbound_call");
        let notice = reset_checked(&mut store, "a", "x", None, next + 86400, Some(&proof))
            .unwrap()
            .unwrap();
        assert_eq!(
            store.sims["a"].last_activity_date.as_deref(),
            Some("2026-06-21")
        );
        assert!(notice.text.contains("已核对通话计费"));
        assert!(store.sims["a"].pending_activity.is_none());
        assert!(
            reset_checked(&mut store, "a", "x", None, next + 86400, Some(&proof))
                .unwrap()
                .is_none()
        );
        assert!(
            apply_communication_event(&mut store, "a", "call:y", "outbound_call", next).is_none()
        );
        assert!(store.sims["a"].pending_activity.is_none());
    }

    #[test]
    fn boundary_16_15_1_0_days_and_no_inferred_suspension() {
        let mut store = StoreFile::default();
        let sim = "a".repeat(64);
        // Start 2026-01-01 + 180d => deadline 2026-06-30.
        store
            .sims
            .insert(sim.clone(), enabled_sim(180, "2026-01-01", 0));

        // 16 days left: 2026-06-14 -> ok, no daily reminder.
        let t16 = ts(2026, 6, 14, 10);
        let v16 = compute(&store.sims[&sim], t16);
        assert_eq!(v16.status, "ok");
        assert_eq!(v16.remaining_days, Some(16));
        assert!(due_daily_reminder(&store, &sim, t16).is_none());

        // 15 days left: 2026-06-15 -> warning, daily reminder due.
        let t15 = ts(2026, 6, 15, 10);
        let v15 = compute(&store.sims[&sim], t15);
        assert_eq!(v15.status, "warning");
        assert_eq!(v15.remaining_days, Some(15));
        let (d15, n15) = due_daily_reminder(&store, &sim, t15).unwrap();
        assert_eq!(d15.format(), "2026-06-15");
        assert_eq!(n15.title, "预付费卡激活提醒");
        assert!(n15.text.contains("剩余天数：15 天"));
        store.sims.get_mut(&sim).unwrap().last_daily_reminder_date = Some(d15.format());
        // Same local day does not send twice.
        assert!(due_daily_reminder(&store, &sim, t15 + 3600).is_none());

        // 1 day left: 2026-06-29 -> warning, daily reminder due.
        let t1 = ts(2026, 6, 29, 8);
        let v1 = compute(&store.sims[&sim], t1);
        assert_eq!(v1.status, "warning");
        assert_eq!(v1.remaining_days, Some(1));
        assert!(due_daily_reminder(&store, &sim, t1).is_some());

        // 0 days left: 2026-06-30 -> expired, no daily reminder, never claims suspended.
        let t0 = ts(2026, 6, 30, 8);
        let v0 = compute(&store.sims[&sim], t0);
        assert_eq!(v0.status, "expired");
        assert_eq!(v0.remaining_days, Some(0));
        assert!(due_daily_reminder(&store, &sim, t0).is_none());
    }

    #[test]
    fn sim_swap_isolation_reboot_persistence_and_default_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prepaid.json");
        let sim_a = "a".repeat(64);
        let sim_b = "b".repeat(64);
        let mut store = StoreFile::default();
        store
            .sims
            .insert(sim_a.clone(), enabled_sim(180, "2026-01-01", 480));
        // SIM B is absent -> defaults to disabled.
        assert!(!store.sims.get(&sim_b).cloned().unwrap_or_default().enabled);
        save_file(&path, &store).unwrap();
        let reloaded = load_file(&path).unwrap();
        assert!(reloaded.sims[&sim_a].enabled);
        assert!(!reloaded.sims.contains_key(&sim_b));
        assert_eq!(
            compute(&reloaded.sims[&sim_a], ts(2026, 6, 15, 0)).status,
            "warning"
        );
    }

    #[test]
    fn timezone_boundary_and_short_offline_no_backfill() {
        let mut store = StoreFile::default();
        let sim = "c".repeat(64);
        // UTC+8, deadline 2026-06-30. At 2026-06-14 16:30 UTC it is already 2026-06-15 00:30 UTC+8 (15 days left).
        store
            .sims
            .insert(sim.clone(), enabled_sim(180, "2026-01-01", 480));
        let utc_before_midnight = ts(2026, 6, 14, 15); // 23:00 UTC+8 -> still June 14 (16d)
        assert!(due_daily_reminder(&store, &sim, utc_before_midnight).is_none());
        let utc_after_local_midnight = ts(2026, 6, 14, 16); // 00:00 UTC+8 -> June 15 (15d)
        let (d, _) = due_daily_reminder(&store, &sim, utc_after_local_midnight).unwrap();
        assert_eq!(d.format(), "2026-06-15");

        // Offline for 3 days (June 16..18), back online June 19 -> only 1 reminder for June 19, no backfill.
        store.sims.get_mut(&sim).unwrap().last_daily_reminder_date = Some("2026-06-15".into());
        let june19 = ts(2026, 6, 19, 2);
        let (d19, n19) = due_daily_reminder(&store, &sim, june19).unwrap();
        assert_eq!(d19.format(), "2026-06-19");
        assert!(n19.text.contains("剩余天数：11 天"));
    }

    #[test]
    fn every_reset_pushes_even_after_daily_reminder_and_dedups_stale_or_duplicate_events() {
        let mut store = StoreFile::default();
        let sim = "d".repeat(64);
        let mut cfg = enabled_sim(180, "2026-01-01", 0);
        cfg.last_daily_reminder_date = Some("2026-06-20".into());
        store.sims.insert(sim.clone(), cfg);

        // Even though daily reminder already sent on 2026-06-20, outbound SMS reset MUST push.
        let t_sms = ts(2026, 6, 20, 12);
        let n1 = apply_communication_event(&mut store, &sim, "sms:op-1", "outbound_sms", t_sms);
        assert!(n1.is_some());
        assert_eq!(n1.unwrap().title, "预付费卡已重新计时");

        // Duplicate event ID is ignored.
        assert!(apply_communication_event(
            &mut store,
            &sim,
            "sms:op-1",
            "outbound_sms",
            t_sms + 10
        )
        .is_none());
        // Stale older timestamp cannot rewind latest date.
        assert!(apply_communication_event(
            &mut store,
            &sim,
            "sms:old",
            "outbound_sms",
            t_sms - 3600
        )
        .is_none());
        // Independent second valid event (answered outbound call) pushes again!
        let n2 =
            apply_communication_event(&mut store, &sim, "call:call-2", "outbound_call", t_sms + 60);
        assert!(n2.is_some());
        assert!(n2.unwrap().text.contains("主动外呼已接通"));
    }

    #[test]
    fn hard_deadline_not_pushed_by_ordinary_sms_and_needs_setup_when_missing_start() {
        let mut store = StoreFile::default();
        let sim = "e".repeat(64);
        // Enabled without start date -> needs_setup (never fakes boot time).
        store.sims.insert(
            sim.clone(),
            SimConfig {
                enabled: true,
                target_id: Some("11111111-1111-4111-8111-111111111111".into()),
                hard_deadline: None,
                ..SimConfig::default()
            },
        );
        assert_eq!(
            compute(&store.sims[&sim], ts(2026, 6, 1, 0)).status,
            "needs_setup"
        );

        // Independent hard deadline 2026-08-01 is NOT pushed back by an outbound SMS on 2026-06-20.
        store.sims.get_mut(&sim).unwrap().hard_deadline = Some("2026-08-01".into());
        let notice = apply_communication_event(
            &mut store,
            &sim,
            "sms:op-9",
            "outbound_sms",
            ts(2026, 6, 20, 12),
        )
        .unwrap();
        let view = compute(&store.sims[&sim], ts(2026, 6, 20, 12));
        assert_eq!(view.effective_deadline.unwrap().format(), "2026-08-01");
        assert!(notice.text.contains("独立硬截止日 2026-08-01 未顺延"));
    }

    #[test]
    fn calendar_months_and_plan_expiry_mode() {
        // Aug 31 + 6 calendar months = Feb 28 (non-leap) or Feb 29 (leap).
        assert_eq!(
            CivilDate::parse("2026-08-31")
                .unwrap()
                .add_months(6)
                .format(),
            "2027-02-28"
        );
        assert_eq!(
            CivilDate::parse("2027-08-31")
                .unwrap()
                .add_months(6)
                .format(),
            "2028-02-29"
        );

        let mut store = StoreFile::default();
        let sim = "f".repeat(64);
        store.sims.insert(
            sim.clone(),
            SimConfig {
                enabled: true,
                mode: Mode::PlanExpiry,
                plan_expiry_date: Some("2026-12-31".into()),
                target_id: Some("11111111-1111-4111-8111-111111111111".into()),
                ..SimConfig::default()
            },
        );
        // Ordinary SMS does not auto-reset PlanExpiry mode.
        assert!(apply_communication_event(
            &mut store,
            &sim,
            "sms:op-10",
            "outbound_sms",
            ts(2026, 12, 20, 10)
        )
        .is_none());
        // Manual confirmation of new plan end date succeeds and pushes reset notice.
        let notice = apply_manual_reset(
            &mut store,
            &sim,
            "req-1",
            Some("2027-12-31".into()),
            ts(2026, 12, 20, 11),
        )
        .unwrap();
        assert!(notice.is_some());
        assert_eq!(
            store.sims[&sim].plan_expiry_date.as_deref(),
            Some("2027-12-31")
        );
        // Double click with same request_id is deduplicated.
        assert!(apply_manual_reset(
            &mut store,
            &sim,
            "req-1",
            Some("2027-12-31".into()),
            ts(2026, 12, 20, 11)
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn nine_pending_notices_surface_backlog_overflow_and_legacy_notice_deserializes() {
        let mut cfg = SimConfig {
            enabled: true,
            ..SimConfig::default()
        };
        let mut overflowed = false;
        for i in 0..9 {
            let notice = OutboundNotice {
                dedup_key: format!("prepaid-reset:sim:{i}"),
                target_id: "test-channel".into(),
                title: format!("t-{i}"),
                text: format!("b-{i}"),
                event: "outbound_sms".into(),
            };
            if queue_pending_notice(&mut cfg, notice) {
                overflowed = true;
            }
        }
        assert!(overflowed);
        assert_eq!(cfg.pending_notices.len(), 8);
        assert_eq!(cfg.dropped_pending_notices, 1);
        assert_eq!(cfg.pending_notices[0].dedup_key, "prepaid-reset:sim:1");

        // Concurrent 10th notice arrives while retrying the first 8; reconcile must keep
        // the concurrent notice AND preserve dropped_pending_notices even after retries succeed.
        let snapshot_keys: std::collections::HashSet<String> = cfg
            .pending_notices
            .iter()
            .map(|n| n.dedup_key.clone())
            .collect();
        queue_pending_notice(
            &mut cfg,
            OutboundNotice {
                dedup_key: "prepaid-reset:sim:concurrent".into(),
                target_id: "target-a".into(),
                title: "t-c".into(),
                text: "b-c".into(),
                event: "outbound_sms".into(),
            },
        );
        assert_eq!(cfg.dropped_pending_notices, 2);
        reconcile_pending_notices(
            &mut cfg,
            &snapshot_keys,
            Some(NoticeStatus {
                kind: "outbound_sms".into(),
                at: 1_700_000_010,
                queued: true,
                delivered: false,
                receipt_id: None,
                error: None,
            }),
        );
        assert_eq!(cfg.pending_notices.len(), 1);
        assert_eq!(
            cfg.pending_notices[0].dedup_key,
            "prepaid-reset:sim:concurrent"
        );
        assert_eq!(cfg.dropped_pending_notices, 2);
        assert_eq!(
            cfg.last_notice.as_ref().and_then(|n| n.error.as_deref()),
            Some("pending_notice_backlog_overflow")
        );

        // Round-trip through JSON persistence retains pending + dropped counts.
        let encoded = serde_json::to_string(&cfg).unwrap();
        let reloaded: SimConfig = serde_json::from_str(&encoded).unwrap();
        assert_eq!(reloaded.pending_notices.len(), 1);
        assert_eq!(reloaded.dropped_pending_notices, 2);

        // Disabling clears both pending and dropped counts.
        let mut disabled = reloaded;
        disabled.enabled = false;
        reconcile_pending_notices(&mut disabled, &std::collections::HashSet::new(), None);
        assert!(disabled.pending_notices.is_empty());
        assert_eq!(disabled.dropped_pending_notices, 0);

        // Legacy NoticeStatus without `queued` field must still deserialize cleanly.
        let legacy: NoticeStatus =
            serde_json::from_str(r#"{"kind":"outbound_sms","at":1700000000,"delivered":true}"#)
                .unwrap();
        assert!(!legacy.queued);
        assert!(legacy.delivered);
        assert!(legacy.error.is_none());
    }

    fn isolated(path: &Path) -> Runtime {
        Runtime {
            undated: vec![],
            swept: None,
            path: path.to_owned(),
            store: None,
            auth: None,
            forwarding: None,
        }
    }
    #[test]
    fn broken_store_is_not_equivalent_to_an_unconfigured_card() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prepaid.json");
        let mut rt = isolated(&path);
        for bad in [
            b"{".as_slice(),
            br#"{}"#,
            br#"{"format":9,"sims":{}}"#,
            &vec![b' '; MAX_STORE_BYTES + 1],
        ] {
            fs::write(&path, bad).unwrap();
            assert!(rt.store().is_err());
            assert!(rt
                .record_activity("abc", "sms:1", "outbound_sms", 1)
                .is_err());
            assert_eq!(fs::read(&path).unwrap(), bad);
        }
        fs::write(&path, br#"{"format":0,"sims":{"abc":{"alias":"legacy"}}}"#).unwrap();
        assert_eq!(rt.store().unwrap().sims["abc"].alias, "legacy");
    }

    #[test]
    fn failed_activity_commit_does_not_announce_or_mutate_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prepaid.json");
        let mut rt = isolated(&path);
        let mut store = rt.store().unwrap().clone();
        let cfg = enabled_sim(180, "2026-01-01", 480);
        store.sims.insert("abc".to_owned(), cfg.clone());
        rt.commit(store).unwrap();
        rt.path = dir.path().to_owned();
        assert!(rt
            .record_activity("abc", "sms:1", "outbound_sms", ts(2026, 6, 1, 0))
            .is_err());
        assert_eq!(rt.store().unwrap().sims["abc"], cfg);
        assert_eq!(load_file(&path).unwrap().sims["abc"], cfg);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn never_commit_a_file_too_large_to_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prepaid.json");
        let mut store = StoreFile::default();
        save_file(&path, &store).unwrap();
        let original = fs::read(&path).unwrap();
        for i in 0..64 {
            let mut cfg = enabled_sim(180, "2026-01-01", 480);
            cfg.seen_events = (0..128)
                .map(|n| format!("sms:00000000-0000-4000-8000-{n:012}"))
                .collect();
            store.sims.insert(format!("{i:064x}"), cfg);
        }
        assert!(save_file(&path, &store).is_err());
        assert_eq!(original, fs::read(&path).unwrap());
    }

    #[test]
    fn retries_stay_with_the_enabled_card_and_destination_across_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prepaid.json");
        let mut rt = isolated(&path);
        let mut store = rt.store().unwrap().clone();
        let id = "a".repeat(64);
        let now = ts(2026, 6, 1, 0);
        let mut cfg = enabled_sim(180, "2026-01-01", 480);
        let old = build_reset_notice(&id, &cfg, "manual_reset", "manual:old", now).unwrap();
        queue_pending_notice(&mut cfg, old);
        cfg.target_id = Some("22222222-2222-4222-8222-222222222222".into());
        let fresh = build_reset_notice(&id, &cfg, "manual_reset", "manual:new", now).unwrap();
        queue_pending_notice(&mut cfg, fresh.clone());
        store.sims.insert(id.clone(), cfg.clone());
        rt.commit(store).unwrap();
        rt.process_due("another", now, |_| panic!("wrong SIM"))
            .unwrap();
        let mut calls = 0;
        let mut send = |n: &OutboundNotice| {
            calls += 1;
            assert_eq!(n, &fresh);
            NoticeStatus {
                kind: n.event.clone(),
                at: now,
                queued: calls == 2,
                delivered: false,
                receipt_id: None,
                error: None,
            }
        };
        rt.process_due(&id, now, &mut send).unwrap();
        let mut reboot = isolated(&path);
        assert_eq!(
            reboot.store().unwrap().sims[&id].pending_notices,
            vec![fresh.clone()]
        );
        reboot.process_due(&id, now + 60, &mut send).unwrap();
        assert_eq!(calls, 2);
        let mut done = isolated(&path);
        done.process_due(&id, now + 120, |_| panic!("duplicate"))
            .unwrap();
        assert!(done.store().unwrap().sims[&id].pending_notices.is_empty());
        done.edit_sim(&id, |cfg| {
            cfg.enabled = false;
            queue_pending_notice(cfg, fresh);
        })
        .unwrap();
        done.process_due(&id, now + 180, |_| panic!("disabled"))
            .unwrap();
    }
    #[test]
    fn daily_confirmation_survives_restart_and_failed_enqueue_retries_today_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prepaid.json");
        let mut rt = isolated(&path);
        let mut store = rt.store().unwrap().clone();
        let id = "b".repeat(64);
        let now = ts(2026, 6, 15, 0);
        store
            .sims
            .insert(id.clone(), enabled_sim(180, "2026-01-01", 480));
        rt.commit(store).unwrap();
        let mut attempts = vec![];
        let mut send = |n: &OutboundNotice| {
            attempts.push(n.dedup_key.clone());
            NoticeStatus {
                kind: n.event.clone(),
                at: now,
                queued: attempts.len() > 1,
                delivered: false,
                receipt_id: None,
                error: None,
            }
        };
        rt.process_due(&id, now, &mut send).unwrap();
        let mut reboot = isolated(&path);
        reboot.process_due(&id, now + 60, &mut send).unwrap();
        let mut again = isolated(&path);
        again
            .process_due(&id, now + 90, |_| panic!("same day"))
            .unwrap();
        again.process_due(&id, now + 4 * 86400, &mut send).unwrap();
        assert_eq!(attempts.len(), 3);
        assert_eq!(attempts[0], attempts[1]);
        assert!(attempts[2].ends_with("2026-06-19"));
    }

    #[test]
    fn repeated_failure_retries_without_rewriting_until_change_or_local_midnight() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prepaid.json");
        let mut rt = isolated(&path);
        let id = "e".repeat(64);
        let mut store = StoreFile::default();
        store
            .sims
            .insert(id.clone(), enabled_sim(180, "2026-01-01", 480));
        rt.commit(store).unwrap();
        let start = ts(2026, 6, 15, 15);
        let mut attempts = 0;
        let mut run = |rt: &mut Runtime, now, error: Option<&str>| {
            rt.process_due(&id, now, |notice| {
                attempts += 1;
                NoticeStatus {
                    kind: notice.event.clone(),
                    at: now,
                    queued: error.is_none(),
                    delivered: false,
                    receipt_id: None,
                    error: error.map(String::from),
                }
            })
            .unwrap();
        };
        run(&mut rt, start, Some("offline"));
        let mut rt = isolated(&path);
        rt.store().unwrap();
        // The same failure must succeed even with an unwritable destination.
        rt.path = dir.path().to_owned();
        run(&mut rt, start + 60, Some("offline"));
        rt.path = path.clone();
        run(&mut rt, start + 120, Some("unavailable"));
        let saved = load_file(&path).unwrap();
        let notice = saved.sims[&id].last_notice.as_ref().unwrap();
        assert_eq!(notice.at, start + 120);
        assert_eq!(notice.error.as_deref(), Some("unavailable"));
        run(&mut rt, start + 3600, Some("unavailable"));
        let saved = load_file(&path).unwrap();
        let notice = saved.sims[&id].last_notice.as_ref().unwrap();
        assert_eq!(notice.at, start + 3600);
        run(&mut rt, start + 3660, None);
        assert_eq!(attempts, 5);
        let saved = load_file(&path).unwrap();
        assert!(saved.sims[&id].last_notice.as_ref().unwrap().queued);
    }

    #[test]
    fn outbound_reset_survives_exit_between_commit_and_queue_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prepaid.json");
        let mut rt = isolated(&path);
        let mut store = rt.store().unwrap().clone();
        let id = "c".repeat(64);
        store
            .sims
            .insert(id.clone(), enabled_sim(180, "2026-01-01", 480));
        rt.commit(store).unwrap();
        let now = ts(2026, 6, 15, 0);
        for (event, reason) in [("sms:one", "outbound_sms"), ("call:two", "outbound_call")] {
            let notice = rt
                .record_activity(&id, event, reason, now)
                .unwrap()
                .unwrap();
            rt = isolated(&path);
            assert!(rt
                .record_activity(&id, event, reason, now + 1)
                .unwrap()
                .is_none());
            assert_eq!(
                rt.store().unwrap().sims[&id].pending_notices,
                vec![notice.clone()]
            );
            let mut sent = 0;
            rt.process_due(&id, now + 60, |n| {
                assert_eq!(n, &notice);
                sent += 1;
                NoticeStatus {
                    kind: n.event.clone(),
                    at: now + 60,
                    queued: true,
                    delivered: false,
                    receipt_id: None,
                    error: None,
                }
            })
            .unwrap();
            assert_eq!(sent, 1);
            let after = load_file(&path).unwrap();
            assert!(after.sims[&id].pending_notices.is_empty());
            assert_eq!(after.sims[&id].last_reason.as_deref(), Some(reason));
        }
    }

    #[test]
    fn configure_cancellation_covers_disable_target_switch_and_extended_deadline() {
        let now = ts(2026, 6, 20, 12);
        let prev = enabled_sim(180, "2026-01-01", 0);

        let mut alias_only = prev.clone();
        alias_only.alias = "更新别名".into();
        let got = configure_notice_cancellation(Some(&prev), &alias_only, now);
        assert_eq!(got, (false, false, false));

        let mut extended = prev.clone();
        extended.last_activity_date = Some("2026-06-20".into());
        let got = configure_notice_cancellation(Some(&prev), &extended, now);
        assert_eq!(got, (false, true, false));

        let mut switched = prev.clone();
        switched.target_id = Some("22222222-2222-4222-8222-222222222222".into());
        let got = configure_notice_cancellation(Some(&prev), &switched, now);
        assert_eq!(got, (true, true, true));

        let mut disabled = prev.clone();
        disabled.enabled = false;
        let got = configure_notice_cancellation(Some(&prev), &disabled, now);
        assert_eq!(got, (true, true, true));
    }

    #[test]
    fn activity_before_time_sync_keeps_its_real_date_and_is_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = isolated(&dir.path().join("prepaid.json"));
        let fingerprint = [3u8; 32];
        let sim = sim_id_hex(&fingerprint);
        let last = ts(2026, 6, 1, 4);
        let mut store = StoreFile::default();
        let mut cfg = enabled_sim(180, "2026-06-01", 480);
        cfg.last_activity_at = Some(last);
        store.sims.insert(sim.clone(), cfg);
        rt.commit(store).unwrap();
        let event = |id: &str| Undated {
            fingerprint,
            event_id: id.into(),
            reason: "outbound_call".into(),
            uptime: 100,
        };
        // 1970, and a clock restored from before the last activity.
        assert!(rt.hold_undated(event("call:1"), 100).unwrap());
        assert!(rt.hold_undated(event("call:1"), last - 5).unwrap());
        assert_eq!(rt.undated.len(), 1);
        assert!(rt.dated(last - 5, 200).is_empty());
        let synced = ts(2026, 9, 1, 4);
        let ready = rt.dated(synced, 700);
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].1, synced - 600);
        assert!(rt.undated.is_empty());
        rt.record_activity(&sim, "call:1", "outbound_call", ready[0].1)
            .unwrap();
        let cfg = &rt.store().unwrap().sims[&sim];
        assert_eq!(cfg.last_activity_date.as_deref(), Some("2026-09-01"));
        // Already recorded, disabled and plan-date cards are never held.
        assert!(!rt.hold_undated(event("call:1"), 100).unwrap());
        rt.edit_sim(&sim, |cfg| cfg.mode = Mode::PlanExpiry)
            .unwrap();
        assert!(!rt.hold_undated(event("call:2"), 100).unwrap());
        rt.edit_sim(&sim, |cfg| {
            cfg.mode = Mode::default();
            cfg.enabled = false;
        })
        .unwrap();
        assert!(!rt.hold_undated(event("call:2"), 100).unwrap());
        let mut other = event("call:3");
        other.fingerprint = [4; 32];
        assert!(!rt.hold_undated(other, 100).unwrap());
    }

    fn held_event(card: u8) -> Undated {
        Undated {
            fingerprint: [card; 32],
            event_id: "sms:shared".into(),
            reason: "outbound_sms".into(),
            uptime: 100,
        }
    }

    fn two_cards(path: &Path) -> Runtime {
        let mut rt = isolated(path);
        let mut store = StoreFile::default();
        for card in [1, 2] {
            let mut cfg = enabled_sim(180, "2026-01-01", 0);
            cfg.target_id = Some(format!("target-{card}"));
            store.sims.insert(sim_id_hex(&[card; 32]), cfg);
        }
        rt.commit(store).unwrap();
        rt
    }

    #[test]
    fn pending_events_use_per_card_identity_even_with_identical_operation_ids() {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = two_cards(&dir.path().join("prepaid.json"));
        for card in [1, 1, 2, 2] {
            assert!(rt.hold_undated(held_event(card), 100).unwrap());
        }
        assert_eq!(rt.undated.len(), 2);
        let synced = ts(2026, 9, 1, 4);
        rt.apply_dated(synced, 700);
        assert!(rt.undated.is_empty());
        let stored = load_file(&rt.path).unwrap();
        for card in [1, 2] {
            let id = sim_id_hex(&[card; 32]);
            let cfg = &stored.sims[&id];
            assert_eq!(cfg.last_activity_at, Some(synced - 600));
            assert_eq!(cfg.pending_notices.len(), 1);
            assert_eq!(cfg.pending_notices[0].target_id, format!("target-{card}"));
            assert!(cfg.pending_notices[0]
                .dedup_key
                .starts_with(&reset_prefix(&id)));
        }
    }

    #[test]
    fn failed_save_does_not_drop_a_held_activity_or_notify_early() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prepaid.json");
        let mut rt = two_cards(&path);
        let synced = ts(2026, 9, 1, 4);
        let id = sim_id_hex(&[1; 32]);
        assert!(rt.hold_undated(held_event(1), 100).unwrap());
        rt.path = dir.path().to_owned();
        assert!(rt.edit_sim(&id, |cfg| cfg.enabled = false).is_err());
        rt.apply_dated(synced, 700);
        assert_eq!(rt.undated.len(), 1);
        assert!(rt.store().unwrap().sims[&id].pending_notices.is_empty());
        rt.path = path;
        rt.apply_dated(synced + 60, 760);
        assert!(rt.undated.is_empty());
        let cfg = &rt.store().unwrap().sims[&id];
        assert_eq!(cfg.last_activity_at, Some(synced - 600));
        assert_eq!(cfg.pending_notices.len(), 1);
    }

    #[test]
    fn pending_events_do_not_survive_an_opt_out_on_the_same_card() {
        for plan in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let mut rt = two_cards(&dir.path().join("prepaid.json"));
            let id = sim_id_hex(&[2; 32]);
            assert!(rt.hold_undated(held_event(2), 100).unwrap());
            let mut first = held_event(1);
            first.event_id = "sms:other".into();
            assert!(rt.hold_undated(first, 100).unwrap());
            rt.edit_sim(&id, |cfg| {
                if plan {
                    cfg.mode = Mode::PlanExpiry;
                } else {
                    cfg.enabled = false;
                }
            })
            .unwrap();
            rt.edit_sim(&id, |cfg| {
                cfg.enabled = true;
                cfg.mode = Mode::default();
            })
            .unwrap();
            let ready = rt.dated(ts(2026, 9, 1, 4), 700);
            assert_eq!(ready.len(), 1);
            assert_eq!(ready[0].0.fingerprint, [1; 32]);
        }
    }

    #[test]
    fn held_activity_of_a_removed_card_is_dropped_and_the_backlog_is_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = isolated(&dir.path().join("prepaid.json"));
        let sim = sim_id_hex(&[3; 32]);
        let mut store = StoreFile::default();
        store
            .sims
            .insert(sim.clone(), enabled_sim(180, "2026-06-01", 480));
        rt.commit(store).unwrap();
        for n in 0..MAX_UNDATED + 3 {
            let event = Undated {
                fingerprint: [3; 32],
                event_id: format!("sms:{n}"),
                reason: "outbound_sms".into(),
                uptime: 1,
            };
            assert!(rt.hold_undated(event, 10).unwrap());
        }
        assert_eq!(rt.undated.len(), MAX_UNDATED);
        assert_eq!(rt.undated[0].event_id, "sms:3");
        rt.commit(StoreFile::default()).unwrap();
        assert!(rt.dated(ts(2026, 9, 1, 4), 700).is_empty());
        assert!(rt.undated.is_empty());
    }

    #[test]
    fn a_timezone_or_clock_step_back_never_repeats_the_reminder() {
        let sim = "ab".repeat(32);
        let mut store = StoreFile::default();
        let mut cfg = enabled_sim(180, "2026-01-01", 480);
        // Deadline 2026-06-30. It is 2026-06-20 08:00 in Asia, still the 19th in the US.
        let now = ts(2026, 6, 20, 0);
        cfg.last_daily_reminder_date = Some("2026-06-20".into());
        cfg.timezone_offset_minutes = -480;
        store.sims.insert(sim.clone(), cfg);
        assert!(due_daily_reminder(&store, &sim, now).is_none());
        assert!(due_daily_reminder(&store, &sim, now + 9 * 3600).is_none());
        assert!(due_daily_reminder(&store, &sim, now + 86_400 + 9 * 3600).is_some());
        // A date far ahead came from a wrong clock and cannot silence reminders.
        store.sims.get_mut(&sim).unwrap().last_daily_reminder_date = Some("2030-01-01".into());
        assert!(due_daily_reminder(&store, &sim, now).is_some());
    }
}
