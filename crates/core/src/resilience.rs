// SPDX-License-Identifier: AGPL-3.0-only
//! Project only fresh, typed, root-owned system reports to authorized readers.
use rustix::fs::{open, Mode, OFlags};
use serde_json::{json, Value};
use std::{fs::File, io::Read, os::unix::fs::MetadataExt, path::Path, time::SystemTime};

const REPORT: &str = "/run/rustsimhub/health/status.json";
const MAX: u64 = 2048;

// Treat radio observations independently. A malformed optional field cannot
// suppress the verified storage report or inject text into an authorized API.
fn radio(v: &Value) -> Option<Value> {
    let mut out = json!({});
    for key in ["wifi", "modem", "last", "recovery", "resets"] {
        let value = v.get(key)?;
        if !value.is_null() && value.as_u64()? > 315_360_000 {
            return None;
        }
        out[key] = value.clone();
    }
    let reason = v["reason"].as_str()?;
    let reset = out["resets"].as_u64().unwrap_or(0) > 0;
    if !matches!(reason, "none" | "intentional" | "fatal" | "watchdog")
        || reset != (reason != "none")
        || reset != out["last"].is_number()
        || (!reset && !out["recovery"].is_null())
    {
        return None;
    }
    out["reason"] = json!(reason);
    Some(out)
}

fn project(v: &Value, age: u64) -> Option<Value> {
    if age > 150 || v["schema"].as_u64() != Some(1) {
        return None;
    }
    let mut out = json!({"schema":1,"age_seconds":age,"read_only":v["read_only"].as_bool()?});
    for (key, allowed) in [
        ("boot", "unknown ok degraded critical"),
        ("storage", "unknown ok warning critical"),
        ("last_shutdown", "unknown normal slow incomplete"),
        ("recovery", "idle blocked waiting backoff service network"),
    ] {
        let word = v[key].as_str()?;
        if !allowed.split_ascii_whitespace().any(|s| s == word) {
            return None;
        }
        out[key] = json!(word);
    }
    let unit = v["blocked_unit"].as_str()?;
    if unit != "unknown"
        && !matches!(
            unit.strip_suffix(".service")?,
            "serial-getty@ttyMSM0"
                | "ssh"
                | "cron"
                | "systemd-logind"
                | "systemd-random-seed"
                | "NetworkManager"
                | "ModemManager"
                | "user@0"
                | "rustsimhub-core"
                | "rustsimhub-edge"
                | "rustsimhub-media"
                | "rustsimhub-ab-storage"
                | "rustsimhub-network-agent"
                | "rustsimhub-carrier-voice"
                | "rustsimhub-speech"
                | "rustsimhub-web-update"
                | "rustsimhub-forwarder"
        )
    {
        return None;
    }
    out["blocked_unit"] = json!(unit);
    for (key, max) in [
        ("pre_eol", 3),
        ("life_time_a", 11),
        ("life_time_b", 11),
        ("attempts", 3),
        ("shutdown_seconds", 604800),
        ("io_errors", u32::MAX as u64),
        ("free_mb", u32::MAX as u64),
        ("write_mb", 1 << 52),
    ] {
        let n = v[key].as_u64()?;
        if n > max {
            return None;
        }
        out[key] = json!(n);
    }
    for key in ["radio_boot", "previous_radio_boot"] {
        if let Some(r) = radio(&v[key]) {
            out[key] = r;
        }
    }
    Some(out)
}

fn read(path: &Path) -> Option<Value> {
    let dir = path.parent()?;
    let dir_meta = dir.symlink_metadata().ok()?;
    if !dir_meta.is_dir() || dir_meta.uid() != 0 || dir_meta.mode() & 0o022 != 0 {
        return None;
    }
    let file = File::from(
        open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()?,
    );
    let m = file.metadata().ok()?;
    if !m.is_file() || m.uid() != 0 || m.nlink() != 1 || m.mode() & 0o022 != 0 || m.len() > MAX {
        return None;
    }
    let age = SystemTime::now()
        .duration_since(m.modified().ok()?)
        .ok()?
        .as_secs();
    let mut raw = Vec::new();
    file.take(MAX + 1).read_to_end(&mut raw).ok()?;
    if raw.len() as u64 != m.len() {
        return None;
    }
    project(&serde_json::from_slice(&raw).ok()?, age)
}

pub(crate) fn current() -> Option<Value> {
    read(Path::new(REPORT))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_radio_evidence() {
        let mut v = json!({"wifi":21,"modem":17,"resets":1,"reason":"intentional",
            "last":37,"recovery":4,"unknown":"secret"});
        assert!(radio(&v).unwrap().get("unknown").is_none());
        v["last"] = json!(null);
        assert!(radio(&v).is_none());
        v["last"] = json!(37);
        v["reason"] = json!("private");
        assert!(radio(&v).is_none());
        v["reason"] = json!("watchdog");
        v["wifi"] = json!(-2);
        assert!(radio(&v).is_none());
    }

    #[test]
    fn strict_and_minimal() {
        let sample = json!({"schema":1,"boot":"ok","storage":"unknown","life_time_a":0,"life_time_b":0,
        "pre_eol":0,"free_mb":45,"write_mb":421,"read_only":false,"io_errors":0,"last_shutdown":"incomplete",
        "shutdown_seconds":308,"blocked_unit":"serial-getty@ttyMSM0.service","recovery":"blocked","attempts":0,"secret":"private"});
        let out = project(&sample, 150).unwrap();
        assert!(out.get("secret").is_none());
        assert_eq!(out["shutdown_seconds"], 308);
        assert!(project(&sample, 151).is_none());
        for (key, value) in [
            ("boot", json!("garbage")),
            ("attempts", json!(-1)),
            ("blocked_unit", json!("private.service")),
            ("write_mb", Value::Null),
            ("life_time_a", json!(12)),
            ("read_only", json!(1)),
        ] {
            let mut bad = sample.clone();
            bad[key] = value;
            assert!(project(&bad, 0).is_none());
        }
    }
}
