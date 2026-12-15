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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub alias: String,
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
    #[serde(default)]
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
    let today = local_date(now_unix, cfg.timezone_offset_minutes);
    cfg.last_activity_at = Some(now_unix);
    cfg.last_activity_date = Some(today.format());
    cfg.last_reason = Some(reason.to_owned());
    // Keep last_daily_reminder_date intact so a same-day reset never causes a
    // second daily reminder on the same local calendar day.
    build_reset_notice(sim_id, cfg, reason, event_id, now_unix)
}

/// Apply a manual reset (or plan expiry confirmation) deduplicated by request_id.
pub fn apply_manual_reset(
    store: &mut StoreFile,
    sim_id: &str,
    request_id: &str,
    plan_expiry_date: Option<String>,
    now_unix: i64,
) -> std::result::Result<Option<OutboundNotice>, &'static str> {
    let cfg = store.sims.entry(sim_id.to_owned()).or_default();
    if !cfg.enabled {
        return Err("prepaid_disabled");
    }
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
        "manual_reset"
    };
    let event_id = format!("manual:{request_id}");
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
    Ok(build_reset_notice(sim_id, cfg, reason, &event_id, now_unix))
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
    if cfg.last_daily_reminder_date.as_deref() == Some(today.format().as_str()) {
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

fn load_file(path: &Path) -> StoreFile {
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
    else {
        return StoreFile::default();
    };
    let Ok(m) = file.metadata() else {
        return StoreFile::default();
    };
    if !m.is_file() || m.nlink() != 1 || m.len() > 262_144 {
        return StoreFile::default();
    }
    let mut bytes = Vec::new();
    if file.take(262_145).read_to_end(&mut bytes).is_err() || bytes.len() > 262_144 {
        return StoreFile::default();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn save_file(path: &Path, store: &StoreFile) -> Result<()> {
    let parent = path.parent().ok_or(Error::Io)?;
    let bytes = serde_json::to_vec(store).map_err(|_| Error::Io)?;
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
    f.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|_| Error::Io)?;
    f.write_all(&bytes).map_err(|_| Error::Io)?;
    f.sync_all().map_err(|_| Error::Io)?;
    fs::rename(&temp, path).map_err(|_| Error::Io)?;
    let _ = fs::File::open(parent).and_then(|d| d.sync_all());
    Ok(())
}

struct Runtime {
    path: PathBuf,
    store: StoreFile,
    forwarding: Option<crate::forwarding::Controller>,
    auth: Option<Arc<Mutex<Auth>>>,
}

static RUNTIME: OnceLock<Mutex<Runtime>> = OnceLock::new();

fn runtime() -> &'static Mutex<Runtime> {
    RUNTIME.get_or_init(|| {
        let path = PathBuf::from(STATE_FILE);
        let store = load_file(&path);
        Mutex::new(Runtime {
            path,
            store,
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
        Ok(_) => NoticeStatus {
            kind: notice.event.clone(),
            at,
            queued: true,
            delivered: false,
            error: None,
        },
        Err(err) => NoticeStatus {
            kind: notice.event.clone(),
            at,
            queued: false,
            delivered: false,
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

pub fn record_outbound_sms(fingerprint: [u8; 32], line: LineEpoch, op_id: &str) {
    let sim_id = sim_id_hex(&fingerprint);
    let now = now_unix();
    let event_id = format!("sms:{op_id}");
    let (notice, fw, auth_arc) = {
        let Ok(mut rt) = runtime().lock() else {
            return;
        };
        let notice =
            apply_communication_event(&mut rt.store, &sim_id, &event_id, "outbound_sms", now);
        if notice.is_some()
            || rt
                .store
                .sims
                .get(&sim_id)
                .is_some_and(|c| c.last_activity_at == Some(now))
        {
            let _ = save_file(&rt.path, &rt.store);
        }
        (notice, rt.forwarding.clone(), rt.auth.clone())
    };
    if let Some(notice) = notice {
        let status = if let Some(auth_arc) = auth_arc {
            if let Ok(auth) = auth_arc.try_lock() {
                if let Some(f) = fw.as_ref() {
                    f.cancel_prepaid_notices(&auth, &daily_prefix(&sim_id));
                }
                deliver_notice(fw.as_ref(), Some(&auth), line, &notice, now)
            } else {
                NoticeStatus {
                    kind: notice.event.clone(),
                    at: now,
                    queued: false,
                    delivered: false,
                    error: Some("auth_busy".into()),
                }
            }
        } else {
            deliver_notice(fw.as_ref(), None, line, &notice, now)
        };
        if let Ok(mut rt) = runtime().lock() {
            if let Some(cfg) = rt.store.sims.get_mut(&sim_id) {
                let mut status = status;
                if !status.queued && queue_pending_notice(cfg, notice) {
                    status.error = Some("pending_notice_backlog_overflow".into());
                }
                cfg.last_notice = Some(status);
                let _ = save_file(&rt.path, &rt.store);
            }
        }
    }
}

pub fn record_outbound_call_answered(fingerprint: [u8; 32], line: LineEpoch, call_id: &str) {
    let sim_id = sim_id_hex(&fingerprint);
    let now = now_unix();
    let event_id = format!("call:{call_id}");
    let (notice, fw, auth_arc) = {
        let Ok(mut rt) = runtime().lock() else {
            return;
        };
        let notice =
            apply_communication_event(&mut rt.store, &sim_id, &event_id, "outbound_call", now);
        if notice.is_some()
            || rt
                .store
                .sims
                .get(&sim_id)
                .is_some_and(|c| c.last_activity_at == Some(now))
        {
            let _ = save_file(&rt.path, &rt.store);
        }
        (notice, rt.forwarding.clone(), rt.auth.clone())
    };
    if let Some(notice) = notice {
        let status = if let Some(auth_arc) = auth_arc {
            if let Ok(auth) = auth_arc.try_lock() {
                if let Some(f) = fw.as_ref() {
                    f.cancel_prepaid_notices(&auth, &daily_prefix(&sim_id));
                }
                deliver_notice(fw.as_ref(), Some(&auth), line, &notice, now)
            } else {
                NoticeStatus {
                    kind: notice.event.clone(),
                    at: now,
                    queued: false,
                    delivered: false,
                    error: Some("auth_busy".into()),
                }
            }
        } else {
            deliver_notice(fw.as_ref(), None, line, &notice, now)
        };
        if let Ok(mut rt) = runtime().lock() {
            if let Some(cfg) = rt.store.sims.get_mut(&sim_id) {
                let mut status = status;
                if !status.queued && queue_pending_notice(cfg, notice) {
                    status.error = Some("pending_notice_backlog_overflow".into());
                }
                cfg.last_notice = Some(status);
                let _ = save_file(&rt.path, &rt.store);
            }
        }
    }
}

fn status_json(
    sim_id: Option<&str>,
    line_status: &str,
    cfg: &SimConfig,
    now: i64,
    forwarding_enabled: bool,
    targets: &[(String, String)],
) -> Value {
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
        "last_notice": cfg.last_notice,
        "forwarding_enabled": forwarding_enabled,
        "targets": targets.iter().map(|(id, kind)| json!({"id": id, "kind": kind})).collect::<Vec<_>>(),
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
    let (fw_enabled, targets) = forwarding
        .map(|f| f.notice_targets(auth))
        .unwrap_or((false, Vec::new()));
    let rt = runtime().lock().map_err(|_| Error::Busy)?;
    let cfg = sim_id
        .as_deref()
        .and_then(|id| rt.store.sims.get(id))
        .cloned()
        .unwrap_or_default();
    Ok(status_json(
        sim_id.as_deref(),
        &line_status,
        &cfg,
        now_unix(),
        fw_enabled,
        &targets,
    ))
}

pub fn api_configure(
    auth: &mut Auth,
    token: &str,
    forwarding: Option<&crate::forwarding::Controller>,
    input: Value,
) -> Result<Value> {
    auth.authorize(token, Scope::NetworkManage)?;
    let (_, line_status, fp) = auth.current_sim_fingerprint()?;
    let Some(fp) = fp else {
        return Err(Error::Forbidden);
    };
    if line_status != "ready" {
        return Err(Error::Forbidden);
    }
    let sim_id = sim_id_hex(&fp);
    let current_tag = &sim_id[..8.min(sim_id.len())];
    let obj = input.as_object().ok_or(Error::InvalidInput)?;
    if let Some(expected) = obj.get("expected_sim_tag").and_then(Value::as_str) {
        if !expected.is_empty() && expected != current_tag {
            return Err(Error::Forbidden);
        }
    }
    let mut rt = runtime().lock().map_err(|_| Error::Busy)?;
    if rt.store.sims.len() >= MAX_SIMS && !rt.store.sims.contains_key(&sim_id) {
        return Err(Error::Busy);
    }
    // Validate and persist into a staged copy before mutating runtime state.
    let mut next_cfg = rt.store.sims.get(&sim_id).cloned().unwrap_or_default();
    let mut cancel_daily = false;
    if let Some(enabled) = obj.get("enabled").and_then(Value::as_bool) {
        next_cfg.enabled = enabled;
        if !enabled {
            cancel_daily = true;
        }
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
    if let Some(mode) = obj.get("mode").and_then(Value::as_str) {
        next_cfg.mode = match mode {
            "days" => {
                let d = obj.get("days").and_then(Value::as_u64).unwrap_or(180);
                if !(1..=3650).contains(&d) {
                    return Err(Error::InvalidInput);
                }
                Mode::Days { days: d as u16 }
            }
            "months" => {
                let m = obj.get("months").and_then(Value::as_u64).unwrap_or(6);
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
        } else if let Some(s) = val.as_str() {
            if CivilDate::parse(s).is_none() {
                return Err(Error::InvalidInput);
            }
            next_cfg.last_activity_date = Some(s.to_owned());
            next_cfg.last_reason = Some("manual_date".into());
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
    if let Some(tz) = obj.get("timezone_offset_minutes").and_then(Value::as_i64) {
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
    if !next_cfg.enabled {
        next_cfg.pending_notices.clear();
        next_cfg.dropped_pending_notices = 0;
    }
    let mut staged = rt.store.clone();
    staged.sims.insert(sim_id.clone(), next_cfg.clone());
    save_file(&rt.path, &staged)?;
    rt.store = staged;
    drop(rt);
    if cancel_daily {
        if let Some(f) = forwarding {
            f.cancel_prepaid_notices(auth, &daily_prefix(&sim_id));
        }
    }
    let (fw_enabled, targets) = forwarding
        .map(|f| f.notice_targets(auth))
        .unwrap_or((false, Vec::new()));
    Ok(status_json(
        Some(&sim_id),
        &line_status,
        &next_cfg,
        now_unix(),
        fw_enabled,
        &targets,
    ))
}

pub fn api_reset(
    auth: &mut Auth,
    token: &str,
    forwarding: Option<&crate::forwarding::Controller>,
    request_id: String,
    plan_expiry_date: Option<String>,
    expected_sim_tag: Option<String>,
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
    let notice = {
        let mut rt = runtime().lock().map_err(|_| Error::Busy)?;
        let mut staged = rt.store.clone();
        let notice = apply_manual_reset(&mut staged, &sim_id, &request_id, plan_expiry_date, now)
            .map_err(|_| Error::InvalidInput)?;
        save_file(&rt.path, &staged)?;
        rt.store = staged;
        notice
    };
    if let Some(f) = forwarding {
        f.cancel_prepaid_notices(auth, &daily_prefix(&sim_id));
    }
    if let Some(notice) = notice {
        let status = deliver_notice(forwarding, Some(auth), line, &notice, now);
        let mut rt = runtime().lock().map_err(|_| Error::Busy)?;
        if let Some(cfg) = rt.store.sims.get_mut(&sim_id) {
            let mut status = status;
            if !status.queued && queue_pending_notice(cfg, notice) {
                status.error = Some("pending_notice_backlog_overflow".into());
            }
            cfg.last_notice = Some(status);
            let _ = save_file(&rt.path, &rt.store);
        }
    }
    let (fw_enabled, targets) = forwarding
        .map(|f| f.notice_targets(auth))
        .unwrap_or((false, Vec::new()));
    let rt = runtime().lock().map_err(|_| Error::Busy)?;
    let cfg = rt.store.sims.get(&sim_id).cloned().unwrap_or_default();
    Ok(status_json(
        Some(&sim_id),
        &line_status,
        &cfg,
        now,
        fw_enabled,
        &targets,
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
        let _ = tokio::task::spawn_blocking(move || {
            let Ok((line, status, Some(fp))) = h.current_sim_fingerprint() else {
                return;
            };
            if status != "ready" {
                return;
            }
            let sim_id = sim_id_hex(&fp);
            let now = now_unix();
            // 1. Retry any pending undelivered reset notices first.
            let pending_list = {
                let Ok(rt) = runtime().lock() else {
                    return;
                };
                rt.store
                    .sims
                    .get(&sim_id)
                    .map(|c| c.pending_notices.clone())
                    .unwrap_or_default()
            };
            if !pending_list.is_empty() {
                if let Ok(guard) = a.try_lock() {
                    let mut succeeded_keys = std::collections::HashSet::new();
                    let mut last_status = None;
                    for notice in pending_list {
                        let st = deliver_notice(fw.as_ref(), Some(&guard), line, &notice, now);
                        if st.queued {
                            succeeded_keys.insert(notice.dedup_key);
                        }
                        last_status = Some(st);
                    }
                    if let Ok(mut rt) = runtime().lock() {
                        if let Some(cfg) = rt.store.sims.get_mut(&sim_id) {
                            reconcile_pending_notices(cfg, &succeeded_keys, last_status);
                            let _ = save_file(&rt.path, &rt.store);
                        }
                    }
                }
            }
            // 2. Check if today's daily reminder is due.
            let due = {
                let Ok(rt) = runtime().lock() else {
                    return;
                };
                due_daily_reminder(&rt.store, &sim_id, now)
            };
            let Some((today, notice)) = due else {
                return;
            };
            let delivery = if let Ok(guard) = a.try_lock() {
                deliver_notice(fw.as_ref(), Some(&guard), line, &notice, now)
            } else {
                return;
            };
            if let Ok(mut rt) = runtime().lock() {
                if let Some(cfg) = rt.store.sims.get_mut(&sim_id) {
                    if delivery.queued {
                        cfg.last_daily_reminder_date = Some(today.format());
                    }
                    cfg.last_notice = Some(delivery);
                    let _ = save_file(&rt.path, &rt.store);
                }
            }
        })
        .await;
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
        let reloaded = load_file(&path);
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
}
