// SPDX-License-Identifier: AGPL-3.0-only
//! Periodic open-source project attribution & anti-scam reminder pushed when
//! SMS forwarding is enabled: at 2 weeks, 2 months, and 6 months after first
//! enablement, and once every year thereafter.
use rustsimhub_auth::Auth;
use rustsimhub_storage::{Handle, LineStatus};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const NOTICE_TITLE: &str = "RustSimHub 免费开源声明 / Free Open-Source Notice";
pub const NOTICE_TEXT: &str = "您当前使用的是完全免费开源的 RustSimHub 项目，由 Viper Boss \
    免费制作并基于 AGPL-3.0 协议开源在 GitHub。如果您是付费购买的此软件，说明您可能被骗了。\
    欢迎支持我们的开源项目：https://github.com/Viper-Boss/RustSimHub\n\
    You are using RustSimHub, a completely free and open-source project created by Viper Boss \
    under the AGPL-3.0 license on GitHub. If you paid for this software, you may have been \
    scammed. Please support our open-source project: https://github.com/Viper-Boss/RustSimHub";
pub const NOTICE_EVENT: &str = "opensource_notice";
pub const STATE_FILE_NAME: &str = "forwarding_opensource_notice.json";
pub const MIN_VALID_UNIX_SECS: i64 = 1_700_000_000;

const DAY_SECS: i64 = 86_400;
const FIRST_DELAY_SECS: i64 = 14 * DAY_SECS;
const SECOND_DELAY_SECS: i64 = 60 * DAY_SECS;
const THIRD_DELAY_SECS: i64 = 180 * DAY_SECS;
const ANNUAL_INTERVAL_SECS: i64 = 365 * DAY_SECS;
const MIN_GAP_BEFORE_SECOND_SECS: i64 = 30 * DAY_SECS;
const MIN_GAP_BEFORE_THIRD_SECS: i64 = 60 * DAY_SECS;
const INITIAL_CHECK_DELAY: Duration = Duration::from_secs(60);
const POLL_INTERVAL: Duration = Duration::from_secs(3600);
const MAX_STATE_BYTES: usize = 4096;

fn default_version() -> u8 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NoticeState {
    #[serde(default = "default_version")]
    pub version: u8,
    #[serde(default)]
    pub first_enabled_at: Option<i64>,
    #[serde(default)]
    pub sent_count: u32,
    #[serde(default)]
    pub last_sent_at: Option<i64>,
}

impl Default for NoticeState {
    fn default() -> Self {
        Self {
            version: default_version(),
            first_enabled_at: None,
            sent_count: 0,
            last_sent_at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TickAction {
    Noop,
    SaveOnly,
    Send { seq: u32, dedup_key: String },
}

pub fn next_due_at(state: &NoticeState) -> Option<i64> {
    let first = state.first_enabled_at?;
    let last = state.last_sent_at.unwrap_or(first);
    match state.sent_count {
        0 => Some(first.saturating_add(FIRST_DELAY_SECS)),
        1 => Some(
            first
                .saturating_add(SECOND_DELAY_SECS)
                .max(last.saturating_add(MIN_GAP_BEFORE_SECOND_SECS)),
        ),
        2 => Some(
            first
                .saturating_add(THIRD_DELAY_SECS)
                .max(last.saturating_add(MIN_GAP_BEFORE_THIRD_SECS)),
        ),
        _ => Some(last.saturating_add(ANNUAL_INTERVAL_SECS)),
    }
}

pub fn evaluate_tick(
    state: &mut NoticeState,
    forwarding_enabled: bool,
    has_target: bool,
    now_unix: i64,
) -> TickAction {
    if now_unix < MIN_VALID_UNIX_SECS || !forwarding_enabled || !has_target {
        return TickAction::Noop;
    }
    if state.first_enabled_at.is_none() {
        state.first_enabled_at = Some(now_unix);
        return TickAction::SaveOnly;
    }
    if next_due_at(state).is_some_and(|due| now_unix >= due) {
        let seq = state.sent_count.saturating_add(1);
        return TickAction::Send {
            seq,
            dedup_key: format!("opensource-notice:v1:seq-{seq}"),
        };
    }
    TickAction::Noop
}

pub fn record_sent(state: &mut NoticeState, seq: u32, now_unix: i64) {
    state.sent_count = state.sent_count.max(seq);
    state.last_sent_at = Some(now_unix);
}

pub fn load_state(path: &Path) -> NoticeState {
    let Ok(file) = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)
    else {
        return NoticeState::default();
    };
    let Ok(meta) = file.metadata() else {
        return NoticeState::default();
    };
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > MAX_STATE_BYTES as u64 {
        return NoticeState::default();
    }
    let mut bytes = Vec::new();
    if file
        .take((MAX_STATE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() > MAX_STATE_BYTES
    {
        return NoticeState::default();
    }
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save_state(path: &Path, state: &NoticeState) -> std::io::Result<()> {
    if state.first_enabled_at.is_none() {
        return Ok(());
    }
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "missing parent"))?;
    let bytes = serde_json::to_vec(state).map_err(std::io::Error::other)?;
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(std::io::Error::other)?;
    let suffix: String = nonce.iter().map(|b| format!("{b:02x}")).collect();
    let temp = parent.join(format!(".opensource-notice-{suffix}.tmp"));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&temp)?;
    file.set_permissions(fs::Permissions::from_mode(0o600))?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    fs::rename(&temp, path)?;
    let _ = fs::File::open(parent).and_then(|dir| dir.sync_all());
    Ok(())
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn tick_once(
    state_path: &Path,
    store: &Handle,
    auth: &Arc<Mutex<Auth>>,
    forwarding: &crate::forwarding::Controller,
    now_unix: i64,
) {
    if now_unix < MIN_VALID_UNIX_SECS {
        return;
    }
    let Ok(line_view) = store.line_status() else {
        return;
    };
    if line_view.status != LineStatus::Ready {
        return;
    }
    let Ok(guard) = auth.try_lock() else {
        return;
    };
    let snapshot = forwarding.notice_snapshot(&guard, None);
    if !snapshot.available || !snapshot.enabled {
        return;
    }
    let Some((target_id, _)) = snapshot.targets.first() else {
        return;
    };
    let mut state = load_state(state_path);
    match evaluate_tick(&mut state, snapshot.enabled, true, now_unix) {
        TickAction::Noop => {}
        TickAction::SaveOnly => {
            let _ = save_state(state_path, &state);
        }
        TickAction::Send { seq, dedup_key } => {
            if forwarding
                .enqueue_prepaid_notice(
                    &guard,
                    target_id,
                    &dedup_key,
                    line_view.line,
                    NOTICE_TITLE,
                    NOTICE_TEXT,
                    NOTICE_EVENT,
                )
                .is_ok()
            {
                record_sent(&mut state, seq, now_unix);
                let _ = save_state(state_path, &state);
            }
        }
    }
}

pub async fn run(
    state_dir: std::path::PathBuf,
    store: Handle,
    auth: Arc<Mutex<Auth>>,
    forwarding: Option<crate::forwarding::Controller>,
) {
    // Locally maintained deployments can keep periodic attribution disabled.
    if cfg!(feature = "disable-opensource-notice") {
        std::future::pending::<()>().await;
        return;
    }
    let Some(forwarding) = forwarding else {
        std::future::pending::<()>().await;
        return;
    };
    let state_path = state_dir.join(STATE_FILE_NAME);
    tokio::time::sleep(INITIAL_CHECK_DELAY).await;
    loop {
        let path = state_path.clone();
        let store_clone = store.clone();
        let auth_clone = auth.clone();
        let fw_clone = forwarding.clone();
        let _ = tokio::task::spawn_blocking(move || {
            tick_once(&path, &store_clone, &auth_clone, &fw_clone, now_unix());
        })
        .await;
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_fires_at_2w_2m_6m_then_annually() {
        let t0 = MIN_VALID_UNIX_SECS + 1_000;
        let mut state = NoticeState::default();

        // First observation with enabled=true anchors first_enabled_at.
        assert_eq!(
            evaluate_tick(&mut state, true, true, t0),
            TickAction::SaveOnly
        );
        assert_eq!(state.first_enabled_at, Some(t0));
        assert_eq!(state.sent_count, 0);

        // 1st push: 2 weeks (+14d)
        let due1 = t0 + FIRST_DELAY_SECS;
        assert_eq!(
            evaluate_tick(&mut state, true, true, due1 - 1),
            TickAction::Noop
        );
        assert_eq!(
            evaluate_tick(&mut state, true, true, due1),
            TickAction::Send {
                seq: 1,
                dedup_key: "opensource-notice:v1:seq-1".into(),
            }
        );
        record_sent(&mut state, 1, due1);

        // 2nd push: 2 months (+60d)
        let due2 = t0 + SECOND_DELAY_SECS;
        assert_eq!(
            evaluate_tick(&mut state, true, true, due2 - 1),
            TickAction::Noop
        );
        assert_eq!(
            evaluate_tick(&mut state, true, true, due2),
            TickAction::Send {
                seq: 2,
                dedup_key: "opensource-notice:v1:seq-2".into(),
            }
        );
        record_sent(&mut state, 2, due2);

        // 3rd push: 6 months (+180d)
        let due3 = t0 + THIRD_DELAY_SECS;
        assert_eq!(
            evaluate_tick(&mut state, true, true, due3 - 1),
            TickAction::Noop
        );
        assert_eq!(
            evaluate_tick(&mut state, true, true, due3),
            TickAction::Send {
                seq: 3,
                dedup_key: "opensource-notice:v1:seq-3".into(),
            }
        );
        record_sent(&mut state, 3, due3);

        // 4th push: 1 year (+365d after 3rd)
        let due4 = due3 + ANNUAL_INTERVAL_SECS;
        assert_eq!(
            evaluate_tick(&mut state, true, true, due4 - 1),
            TickAction::Noop
        );
        assert_eq!(
            evaluate_tick(&mut state, true, true, due4),
            TickAction::Send {
                seq: 4,
                dedup_key: "opensource-notice:v1:seq-4".into(),
            }
        );
        record_sent(&mut state, 4, due4);

        // 5th push: 1 year (+365d after 4th)
        let due5 = due4 + ANNUAL_INTERVAL_SECS;
        assert_eq!(
            evaluate_tick(&mut state, true, true, due5 - 1),
            TickAction::Noop
        );
        assert_eq!(
            evaluate_tick(&mut state, true, true, due5),
            TickAction::Send {
                seq: 5,
                dedup_key: "opensource-notice:v1:seq-5".into(),
            }
        );
    }

    #[test]
    fn ignores_unsynced_clock_and_disabled_forwarding_without_resetting_anchor() {
        let mut state = NoticeState::default();
        assert_eq!(
            evaluate_tick(&mut state, true, true, MIN_VALID_UNIX_SECS - 1),
            TickAction::Noop
        );
        assert_eq!(state.first_enabled_at, None);

        let t0 = MIN_VALID_UNIX_SECS + 5_000;
        assert_eq!(evaluate_tick(&mut state, false, true, t0), TickAction::Noop);
        assert_eq!(state.first_enabled_at, None);

        assert_eq!(evaluate_tick(&mut state, true, false, t0), TickAction::Noop);
        assert_eq!(state.first_enabled_at, None);

        // Anchor once enabled with target, deliver #1, then toggle off & back on.
        assert_eq!(
            evaluate_tick(&mut state, true, true, t0),
            TickAction::SaveOnly
        );
        let due1 = t0 + FIRST_DELAY_SECS;
        assert!(matches!(
            evaluate_tick(&mut state, true, true, due1),
            TickAction::Send { seq: 1, .. }
        ));
        record_sent(&mut state, 1, due1);

        assert_eq!(
            evaluate_tick(&mut state, false, true, due1 + DAY_SECS),
            TickAction::Noop
        );
        assert_eq!(state.first_enabled_at, Some(t0));
        assert_eq!(state.sent_count, 1);

        // Enqueue failure does not advance sent_count.
        assert!(matches!(
            evaluate_tick(&mut state, true, true, t0 + SECOND_DELAY_SECS),
            TickAction::Send { seq: 2, .. }
        ));
        assert_eq!(state.sent_count, 1);
    }

    #[test]
    fn offline_catchup_never_bursts_back_to_back() {
        let t0 = MIN_VALID_UNIX_SECS + 10_000;
        let mut state = NoticeState::default();
        assert_eq!(
            evaluate_tick(&mut state, true, true, t0),
            TickAction::SaveOnly
        );

        // Device stays offline for 200 days before syncing.
        let wake1 = t0 + 200 * DAY_SECS;
        assert_eq!(
            evaluate_tick(&mut state, true, true, wake1),
            TickAction::Send {
                seq: 1,
                dedup_key: "opensource-notice:v1:seq-1".into(),
            }
        );
        record_sent(&mut state, 1, wake1);

        // Even though +60d from t0 already passed, minimum gap prevents burst.
        assert_eq!(
            evaluate_tick(
                &mut state,
                true,
                true,
                wake1 + MIN_GAP_BEFORE_SECOND_SECS - 1
            ),
            TickAction::Noop
        );
        assert_eq!(
            evaluate_tick(&mut state, true, true, wake1 + MIN_GAP_BEFORE_SECOND_SECS),
            TickAction::Send {
                seq: 2,
                dedup_key: "opensource-notice:v1:seq-2".into(),
            }
        );
        record_sent(&mut state, 2, wake1 + MIN_GAP_BEFORE_SECOND_SECS);

        // Minimum gap before 3rd push is 60 days.
        let send2 = wake1 + MIN_GAP_BEFORE_SECOND_SECS;
        assert_eq!(
            evaluate_tick(
                &mut state,
                true,
                true,
                send2 + MIN_GAP_BEFORE_THIRD_SECS - 1
            ),
            TickAction::Noop
        );
        assert_eq!(
            evaluate_tick(&mut state, true, true, send2 + MIN_GAP_BEFORE_THIRD_SECS),
            TickAction::Send {
                seq: 3,
                dedup_key: "opensource-notice:v1:seq-3".into(),
            }
        );
    }

    #[test]
    fn persistence_roundtrip_and_payload_limits() {
        assert!(!NOTICE_TITLE.trim().is_empty() && NOTICE_TITLE.len() <= 128);
        assert!(!NOTICE_TEXT.trim().is_empty() && NOTICE_TEXT.len() <= 1024);
        assert!(!NOTICE_EVENT.trim().is_empty() && NOTICE_EVENT.len() <= 64);
        assert!(NOTICE_TEXT.contains("RustSimHub"));
        assert!(NOTICE_TEXT.contains("Viper Boss"));
        assert!(NOTICE_TEXT.contains("AGPL-3.0"));
        assert!(NOTICE_TEXT.contains("You are using RustSimHub"));
        assert!(NOTICE_TEXT.contains("AGPL-3.0 license"));
        assert!(NOTICE_TEXT.contains("https://github.com/Viper-Boss/RustSimHub"));

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STATE_FILE_NAME);

        // Never writes a file when unanchored.
        let empty = NoticeState::default();
        save_state(&path, &empty).unwrap();
        assert!(!path.exists());

        let state = NoticeState {
            version: 1,
            first_enabled_at: Some(MIN_VALID_UNIX_SECS + 123),
            sent_count: 2,
            last_sent_at: Some(MIN_VALID_UNIX_SECS + 123 + SECOND_DELAY_SECS),
        };
        save_state(&path, &state).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(load_state(&path), state);
    }
}
