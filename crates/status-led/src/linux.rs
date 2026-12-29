// SPDX-License-Identifier: AGPL-3.0-only
use rustsimhub_status_led::{BusinessInput, Color, Inputs, Policy, UpdateInput};
#[cfg(test)]
use std::process::{Command, Stdio};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
mod bus;
mod snapshot;
use snapshot::Snapshot;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[cfg(test)]
#[path = "linux_input_boundary_tests.rs"]
mod input_boundary_tests;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Board {
    name: &'static str,
    leds: [&'static str; 3],
}
const BOARDS: [Board; 2] = [
    Board {
        name: "thwc,ufi003",
        leds: ["red:", "green:wan", "blue:"],
    },
    Board {
        name: "thwc,ufi001c",
        leds: ["red:power", "green:wlan", "blue:wan"],
    },
];
const ACTIVE_DIR: &str = "/run/rustsimhub-status-led";
const ACTIVE_FILE: &str = "/run/rustsimhub-status-led/active.json";

// Inputs are only re-read every 200 ms. Between those reads a steady base
// colour cannot change. Keep the original 20 ms animation cadence for every
// timed pattern, including the tail of a 120 ms activity flash.
fn frame_delay(input: Inputs, color: Color, until_io: Duration) -> Duration {
    if input.disabled
        || !(input.ringing
            || input.upgrading
            || input.configuring
            || input.unread_sms
            || input.missed_calls
            || input.update_available
            || color == Color::Cyan)
    {
        until_io
    } else {
        until_io.min(Duration::from_millis(20))
    }
}
fn checked(path: &Path, uid: u32, mode: u32, limit: u64) -> Result<Vec<u8>> {
    checked_owned(path, uid, None, mode, limit)
}
fn checked_owned(
    path: &Path,
    uid: u32,
    gid: Option<u32>,
    mode: u32,
    limit: u64,
) -> Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        // Reject FIFOs at the metadata check instead of blocking in open().
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let m = file.metadata()?;
    if !m.is_file()
        || m.uid() != uid
        || gid.is_some_and(|g| m.gid() != g)
        || m.mode() & 0o7777 != mode
        || m.nlink() != 1
        || m.len() > limit
    {
        return Err("invalid indicator input metadata".into());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err("indicator input exceeds bound".into());
    }
    Ok(bytes)
}
fn uptime() -> Result<u64> {
    let text = fs::read_to_string("/proc/uptime")?;
    Ok(text
        .split('.')
        .next()
        .ok_or("uptime")?
        .parse::<u64>()?
        .checked_mul(1000)
        .ok_or("uptime")?)
}
fn match_board(compatible: &[u8]) -> Result<Board> {
    let mut matched = None;
    for token in compatible.split(|b| *b == 0) {
        if let Some(board) = BOARDS.iter().copied().find(|b| b.name.as_bytes() == token) {
            if matched.is_some_and(|prev: Board| prev != board) {
                return Err("ambiguous board compatible".into());
            }
            matched = Some(board);
        }
    }
    matched.ok_or_else(|| "board mismatch".into())
}
fn validate_board() -> Result<Board> {
    let board = match_board(&fs::read("/sys/firmware/devicetree/base/compatible")?)?;
    for name in board.leds {
        let path = Path::new("/sys/class/leds").join(name);
        if fs::canonicalize(&path)? != Path::new("/sys/devices/platform/leds/leds").join(name)
            || fs::canonicalize(path.join("device/driver"))?
                != Path::new("/sys/bus/platform/drivers/leds-gpio")
            || fs::read_to_string(path.join("max_brightness"))?.trim() != "1"
        {
            return Err("LED identity mismatch".into());
        }
    }
    Ok(board)
}
fn apply(leds: [&str; 3], color: Color) -> Result<()> {
    for (name, on) in leds.iter().zip(color.channels()) {
        fs::write(
            Path::new("/sys/class/leds").join(name).join("brightness"),
            if on { b"1\n" } else { b"0\n" },
        )?;
    }
    Ok(())
}
fn clear_active() {
    let _ = fs::remove_file(ACTIVE_FILE);
}
fn publish_active(board: Board, now: u64) {
    let Ok(dir) = fs::symlink_metadata(ACTIVE_DIR) else {
        return;
    };
    if !dir.is_dir() || dir.uid() != 0 || dir.gid() != 0 || dir.mode() & 0o7777 != 0o755 {
        return;
    }
    let Ok(bytes) = serde_json::to_vec(&serde_json::json!({
        "expires_ms": now.saturating_add(10_000),
        "board": board.name,
    })) else {
        return;
    };
    let temp = Path::new(ACTIVE_DIR).join(".active.pending");
    let _ = fs::remove_file(&temp);
    let Ok(mut file) = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o644)
        .open(&temp)
    else {
        return;
    };
    if file
        .set_permissions(fs::Permissions::from_mode(0o644))
        .is_ok()
        && file.write_all(&bytes).is_ok()
    {
        let _ = fs::rename(&temp, ACTIVE_FILE);
    } else {
        let _ = fs::remove_file(&temp);
    }
}
const BASE_UNITS: [&str; 8] = [
    "rustsimhub-firstboot.service",
    "rustsimhub-usb.service",
    "rustsimhub-device-firmware.service",
    "rustsimhub-audio-drivers.service",
    "rustsimhub-radio-resume.service",
    "rmtfs.service",
    "ModemManager.service",
    "NetworkManager.service",
];
const BUSINESS_UNITS: [&str; 2] = ["rustsimhub-core.service", "rustsimhub-edge.service"];
/// (failed, activating) from one `systemctl show -p ActiveState` over all
/// units. Paragraphs follow argument order (an alias would report another Id),
/// so they are matched by position. Business units count only once
/// installation is complete; activating ones never mean "configuring".
#[cfg(test)]
fn unit_states(text: &str, complete: bool) -> Result<(bool, bool)> {
    let states = text
        .split(
            "

",
        )
        .filter(|p| !p.trim().is_empty())
        .map(|p| {
            let mut lines = p.lines();
            match (
                lines.next().and_then(|l| l.strip_prefix("ActiveState=")),
                lines.next(),
            ) {
                (Some(state), None) => Ok(state),
                _ => Err("malformed unit status"),
            }
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if states.len() != BASE_UNITS.len() + BUSINESS_UNITS.len() {
        return Err("incomplete unit status".into());
    }
    bus::unit_flags(
        &states.into_iter().map(str::to_owned).collect::<Vec<_>>(),
        complete,
    )
}
fn refresh(runtime: &tokio::runtime::Runtime) -> Result<Inputs> {
    let complete =
        Path::new("/var/lib/rustsimhub/rustsimhub-v1/system/installation.complete").is_file();
    let mut s = runtime.block_on(bus::snapshot(complete))?;
    let root = Path::new("/var/lib/rustsimhub/rustsimhub-v1/system/app");
    if fs::symlink_metadata(root)
        .is_ok_and(|m| m.is_dir() && m.uid() == 0 && m.mode() & 0o777 == 0o700)
    {
        if let Ok(bytes) = checked(&root.join("state.json"), 0, 0o600, 8192) {
            if let Ok(v) = serde_json::from_slice(&bytes) {
                if let Some((available, upgrading)) = rustsimhub_status_led::staged_update(&v) {
                    s.update_available = available;
                    s.upgrading = upgrading;
                }
            }
        }
    }
    Ok(s)
}

fn io_count() -> Option<u64> {
    let text = fs::read_to_string("/sys/block/mmcblk0/stat").ok()?;
    let fields: Vec<_> = text.split_whitespace().collect();
    fields
        .first()?
        .parse::<u64>()
        .ok()?
        .checked_add(fields.get(4)?.parse::<u64>().ok()?)
}
fn business(now: u64) -> Option<BusinessInput> {
    // Root here has no capabilities: Core shares the hint through group root.
    let dir = fs::symlink_metadata("/run/rustsimhub-led-input").ok()?;
    if !dir.is_dir() || dir.uid() != 986 || dir.gid() != 0 || dir.mode() & 0o7777 != 0o2750 {
        return None;
    }
    let bytes = checked_owned(
        Path::new("/run/rustsimhub-led-input/state.json"),
        986,
        Some(0),
        0o640,
        512,
    )
    .ok()?;
    serde_json::from_slice::<BusinessInput>(&bytes)
        .ok()?
        .fresh(now)
}
fn update(now: u64) -> Option<UpdateInput> {
    let dir = fs::symlink_metadata("/run/rustsimhub-led-update").ok()?;
    if !dir.is_dir() || dir.uid() != 0 || dir.mode() & 0o777 != 0o700 {
        return None;
    }
    let bytes = checked(
        Path::new("/run/rustsimhub-led-update/state.json"),
        0,
        0o600,
        512,
    )
    .ok()?;
    serde_json::from_slice::<UpdateInput>(&bytes)
        .ok()?
        .fresh(now)
}
#[cfg(test)]
mod timeline;

fn apply_hints(
    input: &mut Inputs,
    now: u64,
    business_hint: Option<BusinessInput>,
    update_hint: Option<UpdateInput>,
) {
    if let Some(b) = business_hint.and_then(|b: BusinessInput| b.fresh(now)) {
        input.configuring |= b.configuring;
        input.unread_sms = b.unread_sms;
        input.missed_calls = b.missed_calls;
        input.ringing = b.ringing;
    }
    if let Some(u) = update_hint.and_then(|u: UpdateInput| u.fresh(now)) {
        input.upgrading |= u.upgrading;
        input.update_available |= u.available;
    }
}

pub fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--build-info"] {
        println!(
            "{}",
            serde_json::json!({"component":"status-led","source_archive_sha256":option_env!("RUSTSIMHUB_BUILD_SOURCE_SHA256"),"board":"thwc,ufi003","boards":["thwc,ufi003","thwc,ufi001c"],"policy":1,"cellular_probes":false,"per_link_internet":true,"status_state_source":"system-bus-cached-readonly","status_snapshot_seconds":15,"status_snapshot_budget_ms":3000,"status_snapshot_max_age_ms":snapshot::MAX_AGE_MS,"status_readonly_probe":true,"smooth_breathing":false})
        );
        return Ok(());
    }
    if args == ["--probe-readonly"] {
        let board = fs::read("/sys/firmware/devicetree/base/compatible")
            .ok()
            .and_then(|bytes| match_board(&bytes).ok())
            .map(|b| b.name);
        let runtime = bus::runtime()?;
        let input = refresh(&runtime)?;
        println!(
            "{}",
            serde_json::json!({"schema":1,"read_only":true,"scope":"service-network-snapshot","board":board,"business_hint_included":false,"error":input.error,"configuring":input.configuring,"cellular_connected":input.cellular_connected,"cellular_internet":input.cellular_internet,"wifi_connected":input.wifi_connected,"wifi_internet":input.wifi_internet,"internet":input.internet})
        );
        return Ok(());
    }
    if !args.is_empty() && args != ["--off"] {
        return Err("invalid action".into());
    }
    let board = validate_board()?;
    for name in board.leds {
        fs::write(
            Path::new("/sys/class/leds").join(name).join("trigger"),
            b"none\n",
        )?;
    }
    if args == ["--off"] {
        clear_active();
        return apply(board.leds, Color::Off);
    }
    let mode = checked(Path::new("/etc/rustsimhub/status-led.conf"), 0, 0o644, 16)?;
    let disabled = match mode.as_slice() {
        b"auto\n" | b"auto" => false,
        b"off\n" | b"off" => true,
        _ => return Err("invalid mode".into()),
    };
    if disabled {
        clear_active();
    }
    let runtime = bus::runtime()?;
    let mut policy = Policy::default();
    let snapshot = Arc::new(Mutex::new(Snapshot::new(
        Inputs {
            configuring: true,
            ..Inputs::default()
        },
        Instant::now(),
    )));
    let sampler = snapshot.clone();
    thread::spawn(move || loop {
        // Include the query time in the age; publishing a slow result must
        // not give old observations another full lifetime.
        let observed_at = Instant::now();
        let value = refresh(&runtime).unwrap_or(Inputs {
            error: true,
            ..Inputs::default()
        });
        if let Ok(mut slot) = sampler.lock() {
            *slot = Snapshot::new(value, observed_at);
        }
        // Unit and NM state change rarely; every child process costs CPU.
        thread::sleep(Duration::from_secs(15));
    });
    let mut previous = None;
    let start = Instant::now();
    let boot = uptime()?;
    let mut io_next = Instant::now();
    let mut active_next = Instant::now();
    let mut count = None;
    let mut business_hint = None;
    let mut update_hint = None;
    loop {
        let now = boot.saturating_add(start.elapsed().as_millis() as u64);
        let mut input = snapshot
            .lock()
            .map_err(|_| "snapshot lock")?
            .current(Instant::now());
        input.disabled = disabled;
        if !disabled && Instant::now() >= active_next {
            publish_active(board, now);
            active_next = Instant::now() + Duration::from_secs(2);
        }
        if Instant::now() >= io_next {
            count = io_count();
            business_hint = business(now);
            update_hint = update(now);
            io_next = Instant::now() + Duration::from_millis(200);
        }
        apply_hints(&mut input, now, business_hint, update_hint);
        let color = policy.frame(input, now, count);
        if previous != Some(color) {
            apply(board.leds, color)?;
            previous = Some(color);
        }
        thread::sleep(frame_delay(
            input,
            color,
            io_next.saturating_duration_since(Instant::now()),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn idle_frames_sleep_until_input_poll_but_transitions_remain_responsive() {
        let next = Duration::from_millis(200);
        let idle = Inputs::default();
        for steady in [Color::Green, Color::Blue, Color::Red, Color::Yellow] {
            assert_eq!(frame_delay(idle, steady, next), next);
        }
        let fast = Duration::from_millis(20);
        assert_eq!(frame_delay(idle, Color::Cyan, next), fast);
        for active in [
            Inputs {
                ringing: true,
                ..idle
            },
            Inputs {
                unread_sms: true,
                ..idle
            },
            Inputs {
                missed_calls: true,
                ..idle
            },
            Inputs {
                upgrading: true,
                ..idle
            },
            Inputs {
                update_available: true,
                ..idle
            },
            Inputs {
                configuring: true,
                ..idle
            },
        ] {
            assert_eq!(frame_delay(active, Color::Off, next), fast);
            let imminent = Duration::from_millis(4);
            assert_eq!(frame_delay(active, Color::Off, imminent), imminent);
            assert_eq!(
                frame_delay(
                    Inputs {
                        disabled: true,
                        ..active
                    },
                    Color::Off,
                    next
                ),
                next
            );
        }
    }
    /// Unit state text in argument order, as `systemctl show` prints it.
    fn with(id: &str, state: &str) -> String {
        BASE_UNITS
            .iter()
            .chain(&BUSINESS_UNITS)
            .map(|u| {
                format!(
                    "ActiveState={}
",
                    if *u == id { state } else { "active" }
                )
            })
            .collect::<Vec<_>>()
            .join(
                "
",
            )
    }
    #[test]
    fn one_status_query_keeps_the_previous_red_and_white_rules() {
        assert_eq!(unit_states(&with("", ""), true).unwrap(), (false, false));
        assert_eq!(
            unit_states(&with("ModemManager.service", "failed"), true).unwrap(),
            (true, false)
        );
        assert_eq!(
            unit_states(&with("rmtfs.service", "activating"), true).unwrap(),
            (false, true)
        );
        assert_eq!(
            unit_states(&with("rustsimhub-core.service", "failed"), true).unwrap(),
            (true, false)
        );
        // Before installation completes, business units neither turn red nor white.
        assert_eq!(
            unit_states(&with("rustsimhub-edge.service", "failed"), false).unwrap(),
            (false, false)
        );
        assert_eq!(
            unit_states(&with("rustsimhub-core.service", "activating"), true).unwrap(),
            (false, false)
        );
        assert_eq!(
            unit_states(&with("rustsimhub-usb.service", "failed"), false).unwrap(),
            (true, false)
        );
    }
    #[test]
    fn malformed_partial_or_extra_status_is_an_error_not_green() {
        let good = with("", "");
        let mut parts: Vec<_> = good
            .split(
                "

",
            )
            .collect();
        parts.pop();
        assert!(unit_states(
            &parts.join(
                "

"
            ),
            true
        )
        .is_err());
        assert!(unit_states(&good.replacen("ActiveState=", "SubState=", 1), true).is_err());
        assert!(unit_states(
            &good.replacen(
                "ActiveState=active
",
                "ActiveState=active
Id=x
",
                1
            ),
            true
        )
        .is_err());
        assert!(unit_states(
            &format!(
                "{good}
ActiveState=active
"
            ),
            true
        )
        .is_err());
        assert!(unit_states("", true).is_err());
    }
    #[test]
    fn input_metadata_refuses_symlinks_hardlinks_permissions_owner_and_size() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("input");
        fs::write(&file, b"safe").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let uid = fs::metadata(&file).unwrap().uid();
        assert_eq!(checked(&file, uid, 0o600, 4).unwrap(), b"safe");
        assert!(checked(&file, uid + 1, 0o600, 4).is_err());
        assert!(checked(&file, uid, 0o644, 4).is_err());
        assert!(checked(&file, uid, 0o600, 3).is_err());
        let link = dir.path().join("alias");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(checked(&link, uid, 0o600, 4).is_err());
        let hard = dir.path().join("hard");
        fs::hard_link(&file, &hard).unwrap();
        assert!(checked(&file, uid, 0o600, 4).is_err());
    }
    #[test]
    fn board_whitelist_matches_only_ufi003_and_ufi001c() {
        let ufi003 = match_board(b"thwc,ufi003\0qcom,msm8916\0").unwrap();
        assert_eq!(ufi003.name, "thwc,ufi003");
        assert_eq!(ufi003.leds, ["red:", "green:wan", "blue:"]);
        let ufi001c = match_board(b"thwc,ufi001c\0qcom,msm8916\0").unwrap();
        assert_eq!(ufi001c.name, "thwc,ufi001c");
        assert_eq!(ufi001c.leds, ["red:power", "green:wlan", "blue:wan"]);
        assert!(match_board(b"qcom,msm8916\0").is_err());
        assert!(match_board(b"thwc,ufi003\0thwc,ufi001c\0").is_err());
    }
}
