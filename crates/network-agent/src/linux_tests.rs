// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

#[test]
fn history_never_fills_gaps_or_reuses_another_sim() {
    let mut history = RadioHistory::default();
    assert!(history.start("one"));
    assert!(!history.start("one"));
    assert!(history.start("two"));
    assert_eq!(history.boots, 2);
    let now = 1_800_000_000;
    let valid = json!({"signal_percent":0,"signal_recent":true});
    for i in 0..400 {
        assert!(history.observe("a", &valid, now + i * 300));
        assert!(!history.observe("a", &valid, now + i * 300 + 1));
    }
    assert_eq!(history.points.len(), 288);
    assert!(history.observe(
        "b",
        &json!({"signal_percent":91,"signal_recent":false}),
        now + 405 * 300
    ));
    assert!(history.points.is_empty());
    assert_eq!(
        boot_reason("console=x androidboot.bootreason=watchdog secret=hidden"),
        "watchdog"
    );
    assert_eq!(boot_reason("androidboot.bootreason=private"), "unknown");
}
#[test]
fn ims_samples_expire_and_never_cross_registration_or_sim_boundaries() {
    let mut monitor = ImsMonitor {
        started: Some(Instant::now()),
        line: Some(("sim-a".into(), "00101".into(), "home".into())),
        sample: Some(json!({"registration":"registered"})),
        reading_at: 100,
        ..Default::default()
    };
    let mut radio = json!({"registration":"home","operator_code":"00101"});
    monitor.update(&mut radio, "sim-a", 120);
    assert_eq!(radio["ims"]["sampled_at"], 100);
    monitor.update(&mut radio, "sim-a", 125);
    assert!(radio.get("ims").is_none());
    radio["registration"] = "searching".into();
    monitor.update(&mut radio, "sim-b", 126);
    assert!(monitor.line.is_none() && monitor.sample.is_none());
}

fn counter_rates(
    previous: Option<(u64, u64)>,
    current: (u64, u64),
    elapsed: Duration,
) -> (Option<f64>, Option<f64>) {
    let mut rates = RateSampler::default();
    let start = Instant::now();
    if let Some(bytes) = previous {
        assert_eq!(rates.observe(start, bytes), (None, None));
    }
    rates.observe(start + elapsed, current)
}

#[test]
fn zero_is_a_real_counter_baseline_and_idle_speed_is_known_zero() {
    assert_eq!(
        counter_rates(None, (0, 0), Duration::from_secs(2)),
        (None, None)
    );
    assert_eq!(
        counter_rates(Some((0, 0)), (32, 16), Duration::from_secs(2)),
        (Some(16.0), Some(8.0))
    );
    assert_eq!(
        counter_rates(Some((0, 0)), (0, 0), Duration::from_secs(2)),
        (Some(0.0), Some(0.0))
    );
}
#[test]
fn counter_rates_preserve_reset_unknown_and_reject_an_empty_interval() {
    assert_eq!(
        counter_rates(Some((40, 10)), (2, 14), Duration::from_secs(2)),
        (None, Some(2.0))
    );
    assert_eq!(
        counter_rates(Some((0, 0)), (1, 1), Duration::ZERO),
        (None, None)
    );
    assert_eq!(
        counter_rates(Some((20, 10)), (20, 10), Duration::ZERO),
        (None, None)
    );
}
use std::os::unix::fs::symlink;

#[test]
fn lte_signal_uses_extended_snr_without_replacing_cell_measurements() {
    let modem = "/org/freedesktop/ModemManager1/Modem/0";
    let mut cell = json!({"technology":"lte","rsrp":-90.0,"rsrq":-9.3});
    fill_lte_sinr(&mut cell, modem, |args| {
        assert_eq!(args, ["-m", modem, "--signal-get", "-J", "--timeout=2"]);
        Ok(
            r#"{"modem":{"signal":{"lte":{"snr":"-2.5","rsrp":"-93"},"refresh":{"rate":"30"}}}}"#
                .into(),
        )
    });
    assert_eq!(cell["sinr"], -2.5);
    assert_eq!(cell["rsrp"], -90.0);
    assert_eq!(cell["rsrq"], -9.3);
    fill_lte_sinr(&mut cell, modem, |_| {
        panic!("valid cell reading needs no fallback")
    });
    fill_lte_sinr(&mut json!({"technology":"nr5g"}), modem, |_| {
        panic!("LTE SNR must not be used for non-LTE cells")
    });
}

#[test]
fn missing_lte_snr_starts_only_disabled_polling_and_remains_unknown() {
    let modem = "/org/freedesktop/ModemManager1/Modem/0";
    for (rate, snr, expected_requests) in [("0", "--", 2), ("30", "--", 1), ("15", "-3276.8", 1)] {
        let mut cell = json!({"technology":"lte"});
        let mut requests = 0;
        fill_lte_sinr(&mut cell, modem, |args| {
            requests += 1;
            if requests == 1 {
                assert_eq!(args, ["-m", modem, "--signal-get", "-J", "--timeout=2"]);
                return Ok(
                    json!({"modem":{"signal":{"lte":{"snr":snr},"refresh":{"rate":rate}}}})
                        .to_string(),
                );
            }
            assert_eq!(args, ["-m", modem, "--signal-setup=15", "--timeout=2"]);
            Err("setup unavailable".into())
        });
        assert_eq!(requests, expected_requests);
        assert!(cell["sinr"].is_null());
    }
    let mut cell = json!({"technology":"lte"});
    fill_lte_sinr(&mut cell, modem, |_| {
        Err("signal interface unavailable".into())
    });
    assert!(cell["sinr"].is_null());
}

#[test]
fn counter_source_accepts_exact_u64_values_and_rejects_missing_or_malformed_input() {
    let source = json!({"nftables":[
        {"metainfo":{"version":"synthetic"}},
        {"counter":{"family":"inet","table":"rustsimhub_net","name":"rx","bytes":u64::MAX}},
        {"counter":{"family":"inet","table":"rustsimhub_net","name":"tx","bytes":0}}
    ]});
    assert_eq!(parse_counters(&source.to_string()).unwrap(), (u64::MAX, 0));
    for input in ["", "{", "null", "{}", r#"{"nftables":[]}"#] {
        assert!(parse_counters(input).is_err());
    }
    for direction in [1, 2] {
        for bad in [
            Value::Null,
            json!(-1),
            json!(1.5),
            json!("1"),
            json!(18446744073709551616u128.to_string()),
        ] {
            let mut input = source.clone();
            input["nftables"][direction]["counter"]["bytes"] = bad;
            assert!(parse_counters(&input.to_string()).is_err());
        }
        let mut missing = source.clone();
        missing["nftables"]
            .as_array_mut()
            .unwrap()
            .remove(direction);
        assert!(parse_counters(&missing.to_string()).is_err());
    }
    for (field, wrong) in [("family", "ip"), ("table", "foreign"), ("name", "other")] {
        let mut input = source.clone();
        input["nftables"][1]["counter"][field] = json!(wrong);
        assert!(parse_counters(&input.to_string()).is_err());
    }
}

fn read_state(path: &Path) -> Result<State> {
    let state: State =
        serde_json::from_slice(&checked(path, rustix::process::geteuid().as_raw(), 0o600)?)?;
    if !state.valid() {
        return Err("invalid accounting".into());
    }
    Ok(state)
}

#[test]
fn private_ledger_publish_reopen_and_replace_preserve_actual_state() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("meter.json");
    let mut state = State::new("a".repeat(64));
    state
        .sample("boot", &"b".repeat(64), 1793203200, 10, 20)
        .unwrap();
    publish(dir.path().to_str().unwrap(), "meter.json", &state, 0o600).unwrap();
    let mut reopened = read_state(&path).unwrap();
    assert_eq!(
        serde_json::to_value(&reopened).unwrap(),
        serde_json::to_value(&state).unwrap()
    );
    reopened
        .sample("boot", &"b".repeat(64), 1793203200, 11, 22)
        .unwrap();
    publish(dir.path().to_str().unwrap(), "meter.json", &reopened, 0o600).unwrap();
    assert_eq!(
        read_state(&path)
            .unwrap()
            .usage(1793203200)
            .unwrap()
            .total_bytes,
        33
    );
    assert!(!dir.path().join(".meter.json.pending").exists());
}

#[test]
fn corrupt_version_truncation_and_oversize_never_replace_ledger_with_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("meter.json");
    let mut invalid = State::new("a".repeat(64));
    invalid.schema = 2;
    for bytes in [
        b"{\"schema\":".to_vec(),
        serde_json::to_vec(&invalid).unwrap(),
        vec![b' '; LIMIT + 1],
    ] {
        fs::write(&path, &bytes).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(read_state(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn checked_rejects_wrong_mode_owner_links_and_nonregular_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("meter.json");
    let state = State::new("a".repeat(64));
    publish(dir.path().to_str().unwrap(), "meter.json", &state, 0o600).unwrap();
    let uid = rustix::process::geteuid().as_raw();
    assert!(checked(&path, uid + 1, 0o600).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(checked(&path, uid, 0o600).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let alias = dir.path().join("alias");
    symlink(&path, &alias).unwrap();
    assert!(checked(&alias, uid, 0o600).is_err());
    fs::remove_file(&alias).unwrap();
    fs::hard_link(&path, &alias).unwrap();
    assert!(checked(&path, uid, 0o600).is_err());
    assert!(checked(&alias, uid, 0o600).is_err());
    assert!(checked(dir.path(), uid, 0o700).is_err());
}

#[test]
fn restart_drops_an_identical_checkpoint_and_refuses_unsafe_leftovers() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_str().unwrap();
    let path = dir.path().join("meter.json");
    let pending = dir.path().join(".meter.json.pending");
    let mut state = State::new("a".repeat(64));
    publish(base, "meter.json", &state, 0o600).unwrap();
    fs::copy(&path, &pending).unwrap();
    state.was_running = true;
    publish(base, "meter.json", &state, 0o600).unwrap();
    assert!(!pending.exists());
    assert!(read_state(&path).unwrap().was_running);
    fs::copy(&path, &pending).unwrap();
    fs::set_permissions(&pending, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(publish(base, "meter.json", &state, 0o600).is_err());
    fs::remove_file(&pending).unwrap();
    fs::hard_link(&path, &pending).unwrap();
    assert!(publish(base, "meter.json", &state, 0o600).is_err());
}

#[test]
fn every_interrupted_write_is_kept_aside_and_never_blocks_or_replaces_the_ledger() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_str().unwrap();
    let path = dir.path().join("meter.json");
    let pending = dir.path().join(".meter.json.pending");
    let kept = |n: usize| dir.path().join(format!(".meter.json.interrupted-{n}"));
    let mut state = State::new("a".repeat(64));
    publish(base, "meter.json", &state, 0o600).unwrap();
    let mut newer: State = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    newer.policy.enabled = true;
    let full = serde_json::to_vec(&newer).unwrap();
    // Any prefix, a zero-filled block and a complete but uncommitted ledger.
    let mut cuts: Vec<Vec<u8>> = [1, full.len() / 2, full.len() - 1, full.len()]
        .into_iter()
        .map(|n| full[..n].to_vec())
        .collect();
    cuts.insert(0, vec![0; full.len()]);
    for (i, bytes) in cuts.iter().enumerate() {
        fs::write(&pending, bytes).unwrap();
        // The cut can also precede chmod.
        fs::set_permissions(&pending, fs::Permissions::from_mode([0o600, 0o400][i % 2])).unwrap();
        state.was_running = i % 2 == 0;
        publish(base, "meter.json", &state, 0o600).unwrap();
        let saved = read_state(&path).unwrap();
        assert_eq!(saved.was_running, state.was_running);
        assert!(!saved.policy.enabled, "uncommitted ledger was promoted");
        assert_eq!(&fs::read(kept(1)).unwrap(), bytes);
        assert!(!pending.exists());
    }
    // Bounded: the four newest remain, in order.
    for n in 1..=4 {
        assert_eq!(fs::read(kept(n)).unwrap(), cuts[cuts.len() - n]);
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 5);
    // An empty file has nothing to inspect.
    fs::write(&pending, b"").unwrap();
    fs::set_permissions(&pending, fs::Permissions::from_mode(0o600)).unwrap();
    publish(base, "meter.json", &state, 0o600).unwrap();
    assert_eq!(fs::read(kept(1)).unwrap(), full);
}

#[test]
fn a_killed_runtime_report_does_not_stop_later_samples_or_accumulate() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_str().unwrap();
    let pending = dir.path().join(".status.json.pending");
    fs::write(&pending, b"{\"schema\":").unwrap();
    fs::set_permissions(&pending, fs::Permissions::from_mode(0o600)).unwrap();
    publish(base, "status.json", &json!({"schema":1}), 0o640).unwrap();
    let path = dir.path().join("status.json");
    assert_eq!(fs::read(&path).unwrap(), b"{\"schema\":1}");
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o640);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn a_first_write_interrupted_before_any_commit_can_start_again() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_str().unwrap();
    let pending = dir.path().join(".roaming-permit.json.pending");
    fs::write(&pending, b"{").unwrap();
    fs::set_permissions(&pending, fs::Permissions::from_mode(0o600)).unwrap();
    publish(base, "roaming-permit.json", &json!({}), 0o600).unwrap();
    assert_eq!(
        fs::read(dir.path().join("roaming-permit.json")).unwrap(),
        b"{}"
    );
    assert_eq!(
        fs::read(dir.path().join(".roaming-permit.json.interrupted-1")).unwrap(),
        b"{"
    );
}

#[test]
fn failed_publish_retains_old_ledger_and_unexpected_pending_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_str().unwrap();
    let path = dir.path().join("meter.json");
    let pending = dir.path().join(".meter.json.pending");
    let state = State::new("a".repeat(64));
    publish(base, "meter.json", &state, 0o600).unwrap();
    let original = fs::read(&path).unwrap();
    symlink(&path, &pending).unwrap();
    assert!(publish(base, "meter.json", &state, 0o600).is_err());
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::remove_file(&pending).unwrap();
    assert!(publish(base, "meter.json", &"x".repeat(LIMIT), 0o600).is_err());
    assert!(!pending.exists());
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn failed_atomic_rename_keeps_destination_and_new_pending_checkpoint() {
    let dir = tempfile::tempdir().unwrap();
    let destination = dir.path().join("meter.json");
    fs::create_dir(&destination).unwrap();
    fs::write(destination.join("evidence"), b"retained").unwrap();
    let state = State::new("a".repeat(64));
    assert!(publish(dir.path().to_str().unwrap(), "meter.json", &state, 0o600).is_err());
    assert_eq!(fs::read(destination.join("evidence")).unwrap(), b"retained");
    read_state(&dir.path().join(".meter.json.pending")).unwrap();
}

#[test]
fn signal_quality_recent_parses_mmcli_strings_and_booleans() {
    let yes = json!({"modem": {"generic": {"signal-quality": {"value": "0", "recent": "yes"}}}});
    let no = json!({"modem": {"generic": {"signal-quality": {"value": "67", "recent": "no"}}}});
    let bool_true = json!({"modem": {"generic": {"signal-quality": {"recent": true}}}});
    let bool_false = json!({"modem": {"generic": {"signal-quality": {"recent": false}}}});
    let missing = json!({"modem": {"generic": {"signal-quality": {"value": "67"}}}});
    assert_eq!(signal_quality_recent(&yes), Some(true));
    assert_eq!(signal_quality_recent(&no), Some(false));
    assert_eq!(signal_quality_recent(&bool_true), Some(true));
    assert_eq!(signal_quality_recent(&bool_false), Some(false));
    assert_eq!(signal_quality_recent(&missing), None);
}

#[test]
fn waiting_for_the_clock_is_not_a_gap_unless_the_sim_changed() {
    const NOW: i64 = 1_793_000_000;
    let (a, b) = ("a".repeat(64), "b".repeat(64));
    let mut state = State::new("c".repeat(64));
    account(&mut state, "one", &a, NOW, 10, 10);
    account(&mut state, "two", &a, 60, 5, 5);
    assert!(!state.uncertain);
    assert!(undated_bytes(&state, "two", 5, 5));
    assert!(!undated_bytes(&state, "two", 0, 0));
    assert!(!undated_bytes(&state, "one", 10, 10));
    account(&mut state, "two", "", 60, 5, 5);
    assert!(!state.uncertain);
    account(&mut state, "two", &b, 60, 5, 5);
    assert!(state.uncertain);
    // A counter that shrinks at a valid time is still a gap.
    let mut state = State::new("c".repeat(64));
    account(&mut state, "one", &a, NOW, 10, 10);
    account(&mut state, "one", &a, NOW, 9, 10);
    assert!(state.uncertain);
}

#[test]
fn switching_interfaces_never_reopens_an_exhausted_kernel_quota() {
    let now = 1_800_000_000;
    let sim = "a".repeat(64);
    let mut state = State::new("b".repeat(64));
    state.policy.enabled = true;
    state.policy.limit_bytes = 100;
    state.sample("one", &sim, now, 70, 20).unwrap();
    let mut usage = state.report(now).unwrap();
    let first = interface_quota(&mut state, &mut usage, true, None, || unreachable!());
    assert_eq!(first, Some(10));
    let initial = rules(&["wwan0".into(), "wwan1".into()], first, false).unwrap();
    assert_eq!(initial.matches("add quota").count(), 1);
    assert_eq!(initial.matches("quota name cap drop").count(), 4);
    assert!(!initial.contains("add counter"));
    for local in ["wlan0", "usb0"] {
        assert!(rules(&["wwan0".into(), local.into()], first, false).is_err());
    }
    // The last packet exceeded the allowance, so it was never counted.
    let exhausted = interface_quota(&mut state, &mut usage, true, first, || Ok(true));
    assert_eq!(exhausted, Some(0));
    assert!(usage.limit_reached);
    assert_eq!(usage.remaining_bytes, 0);
    let replacement = rules(&["wwan2".into()], exhausted, false).unwrap();
    assert_eq!(replacement.matches("\"wwan2\" drop").count(), 2);
    assert!(!replacement.contains("counter name"));
    assert!(!replacement.contains("wwan0"));
    // No new byte deltas. A second interface change must still remain closed.
    state.sample("one", &sim, now + 2, 70, 20).unwrap();
    let mut next = state.report(now + 2).unwrap();
    assert_eq!(next.total_bytes, 90);
    let closed = interface_quota(&mut state, &mut next, true, exhausted, || unreachable!());
    assert_eq!(closed, Some(0));
    assert!(next.limit_reached);
    // A new policy or period does not inherit a previous kernel observation.
    let mut fresh = state.report(now + 2).unwrap();
    let reopened = interface_quota(&mut state, &mut fresh, true, None, || unreachable!());
    assert_eq!(reopened, Some(10));
}

#[test]
fn failed_quota_read_keeps_the_ledger_and_closes_rebuilt_links() {
    let now = 1_800_000_000;
    let mut state = State::new("b".repeat(64));
    state.sample("one", &"a".repeat(64), now, 1, 2).unwrap();
    let mut usage = state.report(now).unwrap();
    let off = interface_quota(&mut state, &mut usage, true, None, || unreachable!());
    assert_eq!(off, None);
    state.policy.enabled = true;
    let blocked = interface_quota(&mut state, &mut usage, true, Some(100), || {
        Err("missing quota".into())
    });
    assert_eq!(blocked, Some(0));
    assert!(usage.uncertain && usage.limit_reached);
    let mut reloaded: State = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
    let mut after = reloaded.report(now).unwrap();
    assert!(after.uncertain && after.limit_reached);
    assert_eq!(after.total_bytes, 3);
    let closed = interface_quota(&mut reloaded, &mut after, true, None, || unreachable!());
    assert_eq!(closed, Some(0));
}

#[test]
fn every_roaming_registration_is_recognised_and_home_is_not() {
    for (value, expected) in [
        ("roaming", true),
        ("roaming-csfb-not-preferred", true),
        ("roaming-sms-only", true),
        ("home", false),
        ("searching", false),
        ("", false),
    ] {
        assert_eq!(
            roaming_registration(&json!({"registration":value})),
            expected
        );
    }
    assert!(!roaming_registration(&json!({"available":false})));
}

#[test]
fn periodic_meter_skips_only_exact_bytes_and_restores_a_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_str().unwrap();
    let path = dir.path().join("meter.json");
    let inode = || fs::metadata(&path).unwrap().ino();
    let mut state = State::new("a".repeat(64));
    publish(base, "meter.json", &state, 0o600).unwrap();
    let first = inode();
    checkpoint_meter(base, &state).unwrap();
    assert_eq!(inode(), first);

    // A change outside of usage counters still has to survive a restart.
    state.uncertain = true;
    checkpoint_meter(base, &state).unwrap();
    assert_ne!(inode(), first);
    assert!(read_state(&path).unwrap().uncertain);
    let canonical = fs::read(&path).unwrap();
    fs::write(&path, serde_json::to_vec_pretty(&state).unwrap()).unwrap();
    checkpoint_meter(base, &state).unwrap();
    assert_eq!(fs::read(&path).unwrap(), canonical);
    fs::remove_file(&path).unwrap();
    checkpoint_meter(base, &state).unwrap();
    assert_eq!(fs::read(&path).unwrap(), canonical);
    let restored = inode();
    publish(base, "meter.json", &state, 0o600).unwrap();
    assert_ne!(inode(), restored);
}

#[test]
fn periodic_meter_preserves_corruption_and_rejects_unsafe_paths() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_str().unwrap();
    let path = dir.path().join("meter.json");
    let state = State::new("b".repeat(64));
    publish(base, "meter.json", &state, 0o600).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(checkpoint_meter(base, &state).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&path, b"{").unwrap();
    assert!(checkpoint_meter(base, &state).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"{");
    fs::remove_file(&path).unwrap();
    symlink("absent", &path).unwrap();
    assert!(checkpoint_meter(base, &state).is_err());
    assert!(path.is_symlink());
}

#[test]
fn periodic_meter_still_retires_pending_writes_when_idle() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().to_str().unwrap();
    let path = dir.path().join("meter.json");
    let pending = dir.path().join(".meter.json.pending");
    let state = State::new("a".repeat(64));
    publish(base, "meter.json", &state, 0o600).unwrap();
    let first = fs::metadata(&path).unwrap().ino();
    fs::copy(&path, &pending).unwrap();
    checkpoint_meter(base, &state).unwrap();
    assert!(!pending.exists());
    fs::copy(&path, &pending).unwrap();
    fs::write(&pending, b"{").unwrap();
    checkpoint_meter(base, &state).unwrap();
    assert_eq!(
        fs::read(dir.path().join(".meter.json.interrupted-1")).unwrap(),
        b"{"
    );
    symlink("absent", &pending).unwrap();
    assert!(checkpoint_meter(base, &state).is_err());
    assert!(pending.is_symlink());
    assert_eq!(fs::metadata(&path).unwrap().ino(), first);
}

#[test]
fn idle_hint_needs_one_unambiguously_disconnected_gsm_device() {
    let idle = json!({"kind":"gsm","device":"wwan0qmi0","state":"30 (disconnected)","connection_uuid":null});
    assert_eq!(
        idle_gsm_device(&[json!({"kind":"wifi"}), idle.clone()]),
        Some("wwan0qmi0")
    );
    assert_eq!(idle_gsm_device(&[idle.clone(), idle.clone()]), None);
    for (key, value) in [
        ("state", json!("100 (connected)")),
        ("state", json!("300")),
        ("state", Value::Null),
        ("device", json!("bad/iface")),
        ("connection_uuid", json!("active")),
        ("kind", json!("wifi")),
    ] {
        let mut bad = idle.clone();
        bad[key] = value;
        assert_eq!(idle_gsm_device(&[bad]), None);
    }
    let mut missing = idle;
    missing.as_object_mut().unwrap().remove("connection_uuid");
    assert_eq!(idle_gsm_device(&[missing]), None);
}

#[test]
fn rates_use_read_times_across_slow_probes_and_missed_ticks() {
    let start = Instant::now();
    let mut rates = RateSampler::default();
    let mut read = |second, bytes| rates.observe(start + Duration::from_secs(second), bytes);
    // First probe took 2 s. 300 B arrived between t=2 and t=5, not over 5 s.
    assert_eq!(read(2, (0, 0)), (None, None));
    assert_eq!(read(5, (300, 30)), (Some(100.0), Some(10.0)));
    assert_eq!(read(13, (1100, 110)), (Some(100.0), Some(10.0)));
    assert_eq!(read(15, (0, 130)), (None, Some(10.0)));
    assert_eq!(read(17, (200, 150)), (Some(100.0), Some(10.0)));
}
