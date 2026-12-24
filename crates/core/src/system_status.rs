// SPDX-License-Identifier: AGPL-3.0-only
//! Read-only device facts for the web console. Fixed kernel paths only, bounded
//! reads, no subprocess and no serial/IMEI/SIM identifiers. A missing source
//! becomes `null`: the page must show it as unknown, never as a guessed value.
use serde_json::{json, Value};
use std::{fs::File, io::Read, path::Path};

const MAX_READ: u64 = 64 * 1024;
const MAX_APP_MANIFEST: u64 = 8192;
const MAX_THERMAL_ZONES: usize = 32;

fn read_bounded(path: &Path) -> Option<String> {
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(MAX_READ)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}
/// Device-tree strings are NUL-terminated and unvalidated.
fn clean(text: &str) -> Option<String> {
    let value: String = text
        .trim_matches(|c: char| c == '\0' || c.is_whitespace())
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect();
    (!value.is_empty()).then_some(value)
}
/// (busy, total) jiffies of the aggregate `cpu` line. The page derives a
/// percentage from two samples, so a single read never claims a load.
fn cpu_ticks(stat: &str) -> Option<(u64, u64)> {
    let fields = stat
        .lines()
        .find(|l| l.split_whitespace().next() == Some("cpu"))?
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(|v| v.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    if fields.len() < 5 {
        return None;
    }
    let total = fields.iter().try_fold(0u64, |sum, v| sum.checked_add(*v))?;
    let idle = fields[3].checked_add(fields[4])?;
    Some((total.checked_sub(idle)?, total))
}
fn cpu_cores(stat: &str) -> Option<u64> {
    let cores = stat
        .lines()
        .filter(|l| {
            l.split_whitespace().next().is_some_and(|name| {
                name.len() > 3
                    && name.starts_with("cpu")
                    && name[3..].bytes().all(|b| b.is_ascii_digit())
            })
        })
        .count() as u64;
    (cores > 0).then_some(cores)
}
fn meminfo_bytes(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?
        .trim()
        .strip_suffix("kB")?
        .trim()
        .parse::<u64>()
        .ok()?
        .checked_mul(1024)
}
fn first_f64(text: &str) -> Option<f64> {
    text.split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
}
fn pretty_name(text: &str) -> Option<String> {
    clean(
        text.lines()
            .find_map(|l| l.strip_prefix("PRETTY_NAME="))?
            .trim_matches('"'),
    )
}
/// Millidegrees to degrees; implausible sensor values are discarded.
fn celsius(text: &str) -> Option<f64> {
    let value = text.trim().parse::<i64>().ok()? as f64 / 1000.0;
    (-40.0..=150.0).contains(&value).then_some(value)
}
/// Prefer a zone named after the CPU; otherwise report the hottest valid zone.
fn pick_temperature(zones: impl IntoIterator<Item = (String, f64)>) -> Option<f64> {
    let (mut cpu, mut hottest) = (None::<f64>, None::<f64>);
    for (name, value) in zones {
        let name = name.to_ascii_lowercase();
        if name.contains("cpu") || name.contains("apc") {
            cpu = Some(cpu.map_or(value, |v| v.max(value)));
        }
        hottest = Some(hottest.map_or(value, |v| v.max(value)));
    }
    cpu.or(hottest)
}
fn temperature() -> Option<f64> {
    let zones = std::fs::read_dir("/sys/class/thermal").ok()?;
    pick_temperature(
        zones
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("thermal_zone"))
            })
            .take(MAX_THERMAL_ZONES)
            .filter_map(|e| {
                let value = celsius(&read_bounded(&e.path().join("temp"))?)?;
                Some((
                    read_bounded(&e.path().join("type")).unwrap_or_default(),
                    value,
                ))
            }),
    )
}
const MAX_PROCESSES: usize = 240;

fn process_row(pid: u32, status: &str) -> Option<Value> {
    let field = |prefix: &str| status.lines().find_map(|line| line.strip_prefix(prefix));
    let name: String = clean(field("Name:")?)?.chars().take(32).collect();
    let state = field("State:")?.trim().chars().next()?;
    let resident_bytes = meminfo_bytes(status, "VmRSS");
    Some(json!({"pid":pid,"name":name,"state":state,"resident_bytes":resident_bytes}))
}

pub(crate) fn processes() -> Option<Value> {
    let proc = Path::new("/proc");
    let mut pids: Vec<u32> = std::fs::read_dir(proc)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect();
    pids.sort_unstable();
    let mut rows = pids.into_iter().filter_map(|pid| {
        let status = read_bounded(&proc.join(pid.to_string()).join("status"))?;
        process_row(pid, &status)
    });
    let shown: Vec<_> = rows.by_ref().take(MAX_PROCESSES).collect();
    Some(json!({"processes":shown,"truncated":rows.next().is_some()}))
}

fn storage_bytes(path: &Path) -> Option<(u64, u64, u64)> {
    let fs = rustix::fs::statvfs(path).ok()?;
    storage_parts(fs.f_blocks, fs.f_bfree, fs.f_bavail, fs.f_frsize)
}

fn app_storage_bytes(selected: &Path, data: &Path) -> Option<(u64, u64, u64)> {
    use rustix::fs::{open, Mode, OFlags};
    use std::os::unix::fs::MetadataExt;

    // Inspect the read-only bind itself, independent of manifest permissions.
    // An unmounted placeholder or a bind of the root/data volume is not an
    // app partition. Keep the same directory open through both checks.
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let dir = File::from(open(selected, flags, Mode::empty()).ok()?);
    let device = dir.metadata().ok()?.dev();
    for other in [selected.parent()?, Path::new("/"), data] {
        if device == std::fs::metadata(other).ok()?.dev() {
            return None;
        }
    }
    let fs = rustix::fs::fstatvfs(&dir).ok()?;
    storage_parts(fs.f_blocks, fs.f_bfree, fs.f_bavail, fs.f_frsize)
}

fn storage_parts(blocks: u64, bfree: u64, bavail: u64, frsize: u64) -> Option<(u64, u64, u64)> {
    let total = blocks.checked_mul(frsize)?;
    let free = bfree.checked_mul(frsize)?;
    let available = bavail.checked_mul(frsize)?;
    (total > 0 && available <= free && free <= total).then_some((total, available, free))
}

fn wifi_status() -> Value {
    // The installed WLAN is fixed. Its link and private address are available
    // without modem telemetry, network probes, or a privileged service.
    let carrier = read_bounded(Path::new("/sys/class/net/wlan0/carrier"));
    let address = || rustsimhub_media::addresses::wlan0().into_iter().next();
    match carrier.as_deref().map(str::trim) {
        Some("0") => json!({"interface": "wlan0", "connected": false}),
        Some("1") => json!({"interface": "wlan0", "connected": true, "ipv4": address()}),
        _ => Value::Null,
    }
}

// The updater verifies this selection before systemd binds it read-only
// into the service. Missing metadata is expected in standalone Core runs.
fn selected_epoch(path: &Path) -> Option<u64> {
    let mut manifest = String::new();
    File::open(path)
        .ok()?
        .take(MAX_APP_MANIFEST + 1)
        .read_to_string(&mut manifest)
        .ok()?;
    if manifest.len() as u64 > MAX_APP_MANIFEST {
        return None;
    }
    let value: Value = serde_json::from_str(&manifest).ok()?;
    value.get("epoch")?.as_u64().filter(|epoch| *epoch > 0)
}

// A build label is independent of the updater's selected manifest epoch.
fn build_epoch(raw: Option<&str>) -> Option<u64> {
    let value = raw?;
    if !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse::<u64>().ok().filter(|epoch| *epoch > 0)
}

// The signed selection outranks the build fallback. Cargo versions describe
// crates, not the firmware running on the device.
fn release_version(selected: Option<u64>, build: Option<u64>) -> Option<String> {
    selected.or(build).map(|iteration| format!("1.{iteration}"))
}

pub(crate) fn firmware_version() -> Option<String> {
    release_version(
        selected_epoch(Path::new("/opt/rustsimhub/selected/manifest.json")),
        build_epoch(option_env!("RUSTSIMHUB_BUILD_EPOCH")),
    )
}

pub(crate) fn snapshot() -> Value {
    let stat = read_bounded(Path::new("/proc/stat")).unwrap_or_default();
    let mem = read_bounded(Path::new("/proc/meminfo")).unwrap_or_default();
    let ticks = cpu_ticks(&stat);
    let storage = storage_bytes(Path::new("/"));
    // Core sees the persistent data partition through this systemd bind mount.
    // The host path /var/lib/rustsimhub is intentionally hidden in this service.
    let data = Path::new("/var/lib/rustsimhub-core/state");
    let data_storage = storage_bytes(data);
    let app_storage = app_storage_bytes(Path::new("/opt/rustsimhub/selected"), data);
    let string = |path: &str| read_bounded(Path::new(path)).and_then(|t| clean(&t));
    let selected = selected_epoch(Path::new("/opt/rustsimhub/selected/manifest.json"));
    let build = build_epoch(option_env!("RUSTSIMHUB_BUILD_EPOCH"));
    json!({
        "schema": 1,
        "firmware_version": release_version(selected, build),
        "firmware_epoch": selected,
        "build_epoch": build,
        "model": string("/proc/device-tree/model"),
        "kernel": string("/proc/sys/kernel/osrelease"),
        "os": read_bounded(Path::new("/etc/os-release")).and_then(|t| pretty_name(&t)),
        "cpu_cores": cpu_cores(&stat),
        "cpu_busy_ticks": ticks.map(|t| t.0),
        "cpu_total_ticks": ticks.map(|t| t.1),
        "load_1m": read_bounded(Path::new("/proc/loadavg")).and_then(|t| first_f64(&t)),
        "memory_total_bytes": meminfo_bytes(&mem, "MemTotal"),
        "memory_available_bytes": meminfo_bytes(&mem, "MemAvailable"),
        "storage_total_bytes": storage.map(|s| s.0),
        "storage_free_bytes": storage.map(|s| s.1),
        "storage_used_bytes": storage.map(|s| s.0 - s.2),
        "storage_reserved_bytes": storage.map(|s| s.2 - s.1),
        "data_storage_total_bytes": data_storage.map(|s| s.0),
        "data_storage_free_bytes": data_storage.map(|s| s.1),
        "data_storage_used_bytes": data_storage.map(|s| s.0 - s.2),
        "data_storage_reserved_bytes": data_storage.map(|s| s.2 - s.1),
        "app_storage_total_bytes": app_storage.map(|s| s.0),
        "app_storage_free_bytes": app_storage.map(|s| s.1),
        "app_storage_used_bytes": app_storage.map(|s| s.0 - s.2),
        "app_storage_reserved_bytes": app_storage.map(|s| s.2 - s.1),
        "temperature_c": temperature(),
        "uptime_seconds": read_bounded(Path::new("/proc/uptime")).and_then(|t| first_f64(&t)).map(|v| v as u64),
        "wifi": wifi_status(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_ticks_count_idle_and_iowait_as_not_busy() {
        let stat = "cpu  10 0 20 60 10 0 0 0 0 0\ncpu0 5 0 10 30 5 0 0 0 0 0\ncpu1 5 0 10 30 5 0 0 0 0 0\nintr 1\n";
        assert_eq!(cpu_ticks(stat), Some((30, 100)));
        assert_eq!(cpu_cores(stat), Some(2));
    }
    #[test]
    fn malformed_cpu_sources_are_unknown_not_zero() {
        for bad in [
            "",
            "cpu  1 2",
            "cpu  a b c d e",
            "cpux 1 2 3 4 5",
            "cpu0 1 2 3 4 5",
        ] {
            assert_eq!(cpu_ticks(bad), None, "{bad}");
        }
        assert_eq!(cpu_cores("cpu  1 2 3 4 5\ncpux 1\n"), None);
        let overflow = format!("cpu  {} {} 0 0 0", u64::MAX, u64::MAX);
        assert_eq!(cpu_ticks(&overflow), None);
    }
    #[test]
    fn meminfo_needs_the_exact_key_and_unit() {
        let text =
            "MemTotal:        1024 kB\nMemAvailable:     512 kB\nMemTotalX: 9 kB\nBad: 1 MB\n";
        assert_eq!(meminfo_bytes(text, "MemTotal"), Some(1024 * 1024));
        assert_eq!(meminfo_bytes(text, "MemAvailable"), Some(512 * 1024));
        assert_eq!(meminfo_bytes(text, "Mem"), None);
        assert_eq!(meminfo_bytes(text, "Bad"), None);
        assert_eq!(
            meminfo_bytes("MemTotal: 99999999999999999999 kB", "MemTotal"),
            None
        );
    }
    #[test]
    fn strings_are_trimmed_bounded_and_control_free() {
        assert_eq!(clean("Board X\0\n").as_deref(), Some("Board X"));
        assert_eq!(clean("\0 \n"), None);
        assert_eq!(clean("a\u{1b}[2Jb").as_deref(), Some("a[2Jb"));
        assert_eq!(clean(&"x".repeat(500)).unwrap().len(), 128);
        assert_eq!(
            pretty_name("NAME=x\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n").as_deref(),
            Some("Debian GNU/Linux 13 (trixie)")
        );
        assert_eq!(pretty_name("NAME=x\n"), None);
    }
    #[test]
    fn temperature_rejects_implausible_values_and_prefers_cpu_zones() {
        assert_eq!(celsius("46000\n"), Some(46.0));
        for bad in ["", "abc", "200000", "-50000"] {
            assert_eq!(celsius(bad), None, "{bad}");
        }
        assert_eq!(
            pick_temperature([
                ("pa-therm0".to_owned(), 60.0),
                ("cpu0-thermal".to_owned(), 45.0)
            ]),
            Some(45.0)
        );
        assert_eq!(
            pick_temperature([("battery".to_owned(), 31.0), ("pa".to_owned(), 38.0)]),
            Some(38.0)
        );
        assert_eq!(pick_temperature([]), None);
    }
    #[test]
    fn loadavg_and_uptime_reject_non_numbers() {
        assert_eq!(first_f64("0.42 0.3 0.2 1/90 1234\n"), Some(0.42));
        for bad in ["", "NaN 1", "inf", "-1"] {
            assert_eq!(first_f64(bad), None, "{bad}");
        }
    }
    #[test]
    fn absent_storage_is_unknown_and_root_capacity_is_valid() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(storage_bytes(&directory.path().join("missing")), None);
        let (total, available, free) = storage_bytes(Path::new("/")).unwrap();
        assert!(total > 0 && available <= free && free <= total);
    }

    #[test]
    fn app_storage_requires_a_separate_mounted_directory() {
        let directory = tempfile::tempdir().unwrap();
        let selected = directory.path().join("selected");
        let data = directory.path();
        assert_eq!(app_storage_bytes(&selected, data), None);
        std::fs::create_dir(&selected).unwrap();
        assert_eq!(app_storage_bytes(&selected, data), None);
        let link = directory.path().join("link");
        std::os::unix::fs::symlink("/dev/shm", &link).unwrap();
        assert_eq!(app_storage_bytes(&link, data), None);
        let mounted = Path::new("/dev/shm");
        assert_eq!(app_storage_bytes(mounted, mounted), None);
    }

    #[test]
    fn app_storage_can_measure_a_distinct_mount_without_a_manifest() {
        use std::os::unix::fs::MetadataExt;

        // A dedicated tmpfs provides an unprivileged stand-in for a bind.
        let mounted = Path::new("/dev/shm");
        let root = Path::new("/");
        let Some((total, _, _)) = storage_bytes(mounted) else {
            return;
        };
        if mounted.is_symlink() {
            return;
        }
        let device = std::fs::metadata(mounted).unwrap().dev();
        if [root, Path::new("/dev")]
            .iter()
            .all(|path| std::fs::metadata(path).unwrap().dev() != device)
        {
            assert_eq!(app_storage_bytes(mounted, root).unwrap().0, total);
        }
    }

    #[test]
    fn firmware_uses_one_number_and_never_the_crate_version() {
        assert_eq!(
            release_version(Some(218), Some(219)).as_deref(),
            Some("1.218")
        );
        assert_eq!(release_version(None, Some(219)).as_deref(), Some("1.219"));
        assert_eq!(release_version(None, None), None);
    }

    #[test]
    fn build_epoch_accepts_only_positive_decimal_integers() {
        assert_eq!(build_epoch(None), None);
        for bad in [
            "",
            "0",
            "-1",
            "+1",
            "1.5",
            " 1",
            "1 ",
            "18446744073709551616",
        ] {
            assert_eq!(build_epoch(Some(bad)), None, "{bad}");
        }
        assert_eq!(build_epoch(Some("191")), Some(191));
    }

    #[test]
    fn selected_epoch_requires_a_bounded_positive_integer_manifest() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("manifest.json");
        assert_eq!(selected_epoch(&path), None);
        for bad in [
            "",
            "{}",
            r#"{"epoch":"176"}"#,
            r#"{"epoch":0}"#,
            r#"{"epoch":-1}"#,
            r#"{"epoch":1.5}"#,
        ] {
            std::fs::write(&path, bad).unwrap();
            assert_eq!(selected_epoch(&path), None, "{bad}");
        }
        let valid = r#"{"epoch":176}"#;
        std::fs::write(&path, valid).unwrap();
        assert_eq!(selected_epoch(&path), Some(176));
        std::fs::write(
            &path,
            format!("{valid:width$}", width = MAX_APP_MANIFEST as usize + 1),
        )
        .unwrap();
        assert_eq!(selected_epoch(&path), None);
    }

    #[test]
    fn snapshot_has_a_fixed_shape_without_identifiers() {
        let value = snapshot();
        let keys: std::collections::BTreeSet<_> =
            value.as_object().unwrap().keys().cloned().collect();
        let expected: std::collections::BTreeSet<_> = [
            "schema",
            "firmware_version",
            "firmware_epoch",
            "build_epoch",
            "model",
            "kernel",
            "os",
            "cpu_cores",
            "cpu_busy_ticks",
            "cpu_total_ticks",
            "load_1m",
            "memory_total_bytes",
            "memory_available_bytes",
            "storage_total_bytes",
            "storage_free_bytes",
            "storage_used_bytes",
            "storage_reserved_bytes",
            "data_storage_total_bytes",
            "data_storage_free_bytes",
            "data_storage_used_bytes",
            "data_storage_reserved_bytes",
            "app_storage_total_bytes",
            "app_storage_free_bytes",
            "app_storage_used_bytes",
            "app_storage_reserved_bytes",
            "temperature_c",
            "uptime_seconds",
            "wifi",
        ]
        .map(str::to_owned)
        .into_iter()
        .collect();
        assert_eq!(keys, expected);
        assert_eq!(value["firmware_version"], json!(firmware_version()));
        assert_eq!(
            value["build_epoch"],
            json!(build_epoch(option_env!("RUSTSIMHUB_BUILD_EPOCH")))
        );
    }

    #[test]
    fn storage_parts_separate_used_reserved_and_available() {
        let (total, available, free) = storage_parts(1000, 900, 800, 4096).unwrap();
        assert_eq!(total, 4_096_000);
        assert_eq!(total - free, 409_600);
        assert_eq!(free - available, 409_600);
        assert_eq!(available, 3_276_800);
        assert_eq!(storage_parts(1000, 800, 900, 4096), None);
        assert_eq!(storage_parts(1000, 1001, 900, 4096), None);
        assert_eq!(storage_parts(0, 0, 0, 4096), None);
    }
}
