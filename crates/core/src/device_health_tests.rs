// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

fn system(busy: u64, total: u64) -> Value {
    json!({"cpu_busy_ticks":busy,"cpu_total_ticks":total,
        "memory_total_bytes":1000,"memory_available_bytes":600,"temperature_c":41.26,
        "storage_total_bytes":1000,"storage_free_bytes":500,
        "data_storage_total_bytes":1000,"data_storage_free_bytes":900,
        "wifi":{"connected":true}})
}
fn counter(source: &str, rx: u64, tx: u64) -> Option<Counter> {
    Some(Counter {
        source: source.into(),
        rx,
        tx,
    })
}
fn list(rows: &[(u64, &str)]) -> Value {
    json!({"truncated":false,"processes":rows.iter()
        .map(|(pid,name)| json!({"pid":pid,"name":name})).collect::<Vec<_>>()})
}
fn all_services(pid: u64) -> Value {
    list(&[
        (1, "systemd"),
        (10, "NetworkManager"),
        (11, "ModemManager"),
        (12, "rustsimhub-netw"),
        (pid, "rustsimhub-edge"),
        (14, "rustsimhub-stat"),
    ])
}
fn reading(at: u64, busy: u64, total: u64) -> Reading {
    Reading {
        at,
        system: system(busy, total),
        wifi: counter("3:1", at * 100, at * 10),
        mobile: None,
        processes: Some(all_services(13)),
    }
}
fn healthy() -> (Value, Value) {
    (
        json!({"cellular":{"registration":"home"},"policy":{"enabled":false},
            "usage":{"uncertain":false,"limit_reached":false}}),
        json!({"configured":true,"enabled":true,"state":"running","process_state_verified":true}),
    )
}
fn facts<'a>(
    uptime: u64,
    system: &'a Value,
    network: Option<&'a Value>,
    forwarding: Option<&'a Value>,
) -> Facts<'a> {
    Facts {
        now: 1_793_000_000,
        uptime,
        line_status: LineStatus::Ready,
        system,
        network,
        forwarding,
        has_status_light: true,
    }
}
fn find<'a>(rows: &'a [Value], id: &str) -> &'a Value {
    rows.iter().find(|row| row["id"] == id).unwrap()
}

#[test]
fn heat_warning_and_load_correlation_require_fresh_consecutive_measurements() {
    let mut m = Monitor::default();
    let mut current = system(0, 0);
    current["temperature_c"] = json!(75.0);
    let (network, forwarding) = healthy();
    let checks = |m: &Monitor, current: &Value| {
        evaluate(m, &facts(420, current, Some(&network), Some(&forwarding)))
    };
    for i in 1..=7 {
        let mut r = reading(i * 60, i * 70, i * 100);
        r.system["temperature_c"] = json!(75.0);
        m.record(r);
    }
    let rows = checks(&m, &current);
    assert_eq!(find(&rows, "power")["value"], 70.0);
    assert_eq!(find(&rows, "temperature")["level"], "warning");
    current["temperature_c"] = json!(90.0);
    assert_eq!(
        find(&checks(&m, &current), "temperature")["level"],
        "critical"
    );
    current["temperature_c"] = Value::Null;
    let rows = checks(&m, &current);
    assert_eq!(find(&rows, "temperature")["level"], "unknown");
    assert!(!rows.iter().any(|row| row["id"] == "power"));
    assert_eq!(m.hot_load(511), None);
    assert_eq!(m.hot_load(419), None);
    for (metric, value) in [(0, None), (2, None), (0, Some(69.9)), (2, Some(74.9))] {
        let saved = m.samples[4].values[metric];
        m.samples[4].values[metric] = value;
        assert_eq!(m.hot_load(420), None);
        m.samples[4].values[metric] = saved;
    }
    m.samples.remove(4);
    assert_eq!(m.hot_load(420), None);
    m.samples.clear();
    assert_eq!(m.hot_load(420), None);
}

#[test]
fn rates_need_two_adjacent_readings_of_the_same_source() {
    let mut m = Monitor::default();
    m.record(reading(100, 0, 0));
    assert_eq!(m.samples[0].values[0], None);
    assert_eq!(m.samples[0].values[5], None);
    m.record(reading(160, 25, 100));
    assert_eq!(m.samples[1].values[0], Some(25.0));
    assert_eq!(m.samples[1].values[5], Some(100.0));
    assert_eq!(m.samples[1].values[6], Some(10.0));
    assert_eq!(m.samples[1].values[7], None, "a missing source is not zero");
    // Reconnected Wi-Fi restarts the counters.
    let mut next = reading(220, 50, 200);
    next.wifi = counter("3:2", 5, 5);
    m.record(next);
    assert_eq!(m.samples[2].values[5], None);
    // A long pause must not be averaged into one point.
    let mut late = reading(600, 90, 300);
    late.wifi = counter("3:2", 50, 50);
    m.record(late);
    assert_eq!(m.samples[3].values[0], None);
    assert_eq!(m.samples[3].values[5], None);
    // A counter that goes backwards is not a negative or huge rate.
    let mut back = reading(660, 10, 10);
    back.wifi = counter("3:2", 1, 60);
    m.record(back);
    assert_eq!(m.samples[4].values[0], None);
    assert_eq!(m.samples[4].values[5], None);
}

#[test]
fn trend_marks_every_unmeasured_interval_and_never_joins_across_one() {
    let mut m = Monitor::default();
    let empty = m.trend(5000, 3600);
    assert_eq!(empty["points"], json!([]));
    assert_eq!(empty["gaps"], json!([[3600, 0]]));
    assert_eq!(empty["peaks"][0], Value::Null);
    for at in (2000..=2300).step_by(60).chain((3200..=3500).step_by(60)) {
        m.record(reading(at, at, at * 2));
    }
    let trend = m.trend(4000, 3600);
    // Before the first sample, the pause, and the silent sampler at the end.
    assert_eq!(trend["gaps"], json!([[3600, 2000], [1700, 800], [500, 0]]));
    assert_eq!(trend["samples"], 12);
    assert_eq!(trend["points"][0][3], 41.3);
    assert_eq!(trend["peaks"][0], 50.0);
    // Merged points stop at a gap as well.
    let day = m.trend(4000, 86_400);
    assert_eq!(day["point_seconds"], 360);
    let ages: Vec<_> = day["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p[0].as_u64().unwrap())
        .collect();
    assert_eq!(ages, [1700, 500]);
}

#[test]
fn a_full_day_is_bounded_and_fits_one_frame() {
    let mut m = Monitor::default();
    for n in 0..CAPACITY as u64 + 30 {
        let mut r = reading(1000 + n * 61, n * 37, n * 100);
        r.wifi = counter("3:1", n * 900_000_000, n * 900_000_000);
        r.mobile = r.wifi.clone();
        m.record(r);
    }
    assert_eq!(m.samples.len(), CAPACITY);
    let now = m.samples.back().unwrap().at;
    for window in [3600, 21_600, 86_400] {
        let trend = m.trend(now, window);
        assert!(trend["points"].as_array().unwrap().len() <= MAX_POINTS + 1);
        assert_eq!(trend["gaps"], json!([]));
        assert!(serde_json::to_vec(&trend).unwrap().len() < 32 * 1024);
    }
}

#[test]
fn services_are_stopped_or_restarting_only_when_the_list_proves_it() {
    let (network, forwarding) = healthy();
    let sys = system(0, 0);
    let state = |m: &Monitor, id: &str| {
        let at = m.samples.back().unwrap().at;
        evaluate(m, &facts(at, &sys, Some(&network), Some(&forwarding)))
            .into_iter()
            .find(|row| row["service"] == id)
            .unwrap()
    };
    let mut m = Monitor::default();
    let tick = |m: &mut Monitor, n: u64, processes: Option<Value>| {
        let mut r = reading(100 + n * 60, n, n * 2);
        r.processes = processes;
        m.record(r);
    };
    tick(&mut m, 0, Some(all_services(13)));
    assert_eq!(state(&m, "web")["level"], "ok");
    // One missed reading can be a normal restart; two in a row cannot.
    let gone = list(&[(1, "systemd"), (10, "NetworkManager")]);
    tick(&mut m, 1, Some(gone.clone()));
    assert_eq!(state(&m, "web")["level"], "ok");
    tick(&mut m, 2, Some(gone));
    assert_eq!(state(&m, "web")["reason"], "stopped");
    assert_eq!(state(&m, "network_manager")["level"], "ok");
    // A hidden or cut-off list says nothing about services.
    let mut cut = all_services(13);
    cut["truncated"] = true.into();
    for unusable in [None, Some(cut), Some(list(&[(40, "rustsimhub-core")]))] {
        tick(&mut m, 3, unusable);
        assert_eq!(state(&m, "web")["level"], "unknown");
    }
    for (n, pid) in [(4, 20), (5, 21), (6, 22)] {
        tick(&mut m, n, Some(all_services(pid)));
    }
    let row = state(&m, "web");
    assert_eq!(
        (&row["level"], &row["value"]),
        (&json!("warning"), &json!(3))
    );
    assert_eq!(state(&m, "modem_manager")["level"], "ok");
    for n in 7..70 {
        tick(&mut m, n, Some(all_services(22)));
    }
    assert_eq!(state(&m, "web")["level"], "ok", "an hour without restarts");
}

#[test]
fn a_helper_with_the_same_name_is_not_a_restart() {
    let mut s = Service::default();
    s.observe(60, [12].into());
    s.observe(120, [12, 90].into());
    s.observe(180, [12].into());
    assert!(s.restarts.is_empty());
}

#[test]
fn thresholds_and_missing_values_are_kept_apart() {
    let level = |value| threshold("memory", value, 90.0, 95.0)["level"].clone();
    assert_eq!(level(None), "unknown");
    assert_eq!(level(Some(0.0)), "ok");
    assert_eq!(level(Some(89.9)), "ok");
    assert_eq!(level(Some(90.0)), "warning");
    assert_eq!(level(Some(95.0)), "critical");
    let mut m = Monitor::default();
    for n in 0..8 {
        m.record(reading(n * 60 + 60, n * 95, n * 100));
    }
    // Seven intervals are too few to call the load sustained.
    assert_eq!(m.sustained_cpu(480), None);
    m.record(reading(540, 8 * 95, 800));
    assert_eq!(m.sustained_cpu(540), Some(95.0));
}

#[test]
fn stale_or_absent_sources_never_look_healthy() {
    let m = Monitor::default();
    let nothing = json!({});
    let mut f = facts(1000, &nothing, None, None);
    f.now = 60;
    f.line_status = LineStatus::Unavailable;
    let rows = evaluate(&m, &f);
    assert!(rows.iter().all(|row| row["level"] != "ok"), "{rows:?}");
    assert_eq!(find(&rows, "clock")["reason"], "unsynced");
    assert_eq!(find(&rows, "network_monitor")["reason"], "stale");
    assert_eq!(find(&rows, "sampling")["reason"], "starting");
    assert!(!rows.iter().any(|row| row["id"] == "registration"));
    let mut m = Monitor::default();
    m.record(reading(100, 0, 0));
    let (network, forwarding) = healthy();
    let sys = system(0, 0);
    let rows = evaluate(&m, &facts(900, &sys, Some(&network), Some(&forwarding)));
    assert_eq!(find(&rows, "sampling")["reason"], "stale");
    assert_eq!(find(&rows, "sampling")["value"], 800);
}

#[test]
fn network_and_delivery_states_map_to_separate_areas() {
    let m = Monitor::default();
    let sys = system(0, 0);
    let (network, forwarding) = healthy();
    let run = |n: &Value, f: &Value| evaluate(&m, &facts(100, &sys, Some(n), Some(f)));
    for (value, level, reason) in [
        ("home", "ok", "ok"),
        ("home-csfb-not-preferred", "ok", "ok"),
        ("home-sms-only", "warning", "sms_only"),
        ("roaming-sms-only", "warning", "sms_only"),
        ("roaming", "info", "roaming"),
        ("denied", "critical", "denied"),
        ("searching", "warning", "searching"),
        ("idle", "warning", "unregistered"),
        ("", "unknown", "unread"),
        ("new-state", "unknown", "unread"),
    ] {
        let mut n = network.clone();
        n["cellular"]["registration"] = value.into();
        let rows = run(&n, &forwarding);
        let row = find(&rows, "registration");
        assert_eq!(
            (&row["level"], &row["reason"]),
            (&json!(level), &json!(reason))
        );
        assert_eq!(row["area"], "network");
    }
    for (usage, reason) in [
        (
            json!({"uncertain":true,"clock_pending":true}),
            "clock_pending",
        ),
        (json!({"uncertain":true}), "uncertain"),
        (
            json!({"uncertain":false,"limit_reached":true}),
            "limit_reached",
        ),
        (json!({}), "unread"),
    ] {
        let mut n = network.clone();
        n["usage"] = usage;
        n["policy"]["enabled"] = true.into();
        assert_eq!(find(&run(&n, &forwarding), "metering")["reason"], reason);
    }
    for (change, level, reason) in [
        (json!({"configured":false}), "info", "unconfigured"),
        (json!({"configured":true,"enabled":false}), "info", "off"),
        (
            json!({"configured":true,"enabled":true,"state":"awaiting_service"}),
            "critical",
            "stopped",
        ),
        (
            json!({"configured":true,"enabled":true,"state":"running","process_state_verified":false}),
            "critical",
            "stopped",
        ),
        (
            json!({"configured":true,"enabled":true,"state":"awaiting_service","recovery":{"attempts":2}}),
            "critical",
            "recovering",
        ),
    ] {
        let rows = run(&network, &change);
        let row = find(&rows, "forwarding");
        assert_eq!(
            (&row["level"], &row["reason"]),
            (&json!(level), &json!(reason))
        );
        assert_eq!(row["area"], "delivery");
    }
    let mut waiting = forwarding.clone();
    waiting["oldest_pending_seconds"] = 601.into();
    assert_eq!(
        find(&run(&network, &waiting), "backlog")["level"],
        "warning"
    );
}

#[test]
fn prepaid_notice_covers_the_inserted_sim_and_never_repeats_its_details() {
    let status = |days: Value, extra: Value| {
        let mut v = json!({"enabled":true,"sim_ready":true,"remaining_days":days,
            "alias":"private","sim_tag":"abcdef01","target_id":"private",
            "effective_deadline":"2026-12-30"});
        for (key, value) in extra.as_object().unwrap() {
            v[key] = value.clone();
        }
        v
    };
    let reason = |v: &Value| prepaid_notice(7, v).map(|n| n["reason"].as_str().unwrap().to_owned());
    assert_eq!(reason(&status(json!(0), json!({}))).unwrap(), "expired");
    assert_eq!(reason(&status(json!(-4), json!({}))).unwrap(), "expired");
    assert_eq!(reason(&status(json!(1), json!({}))).unwrap(), "due");
    assert_eq!(reason(&status(json!(15), json!({}))).unwrap(), "due");
    assert_eq!(reason(&status(json!(16), json!({}))), None);
    assert_eq!(reason(&status(Value::Null, json!({}))), None);
    assert_eq!(
        reason(&status(
            json!(90),
            json!({"last_notice":{"state":"failed","at":5}})
        ))
        .unwrap(),
        "reminder_failed"
    );
    assert_eq!(
        reason(&status(
            json!(90),
            json!({"pending_activity":{"label":"x"}})
        ))
        .unwrap(),
        "confirm_billing"
    );
    assert_eq!(reason(&status(json!(1), json!({"enabled":false}))), None);
    assert_eq!(reason(&status(json!(1), json!({"sim_ready":false}))), None);
    let text = prepaid_notice(7, &status(json!(3), json!({})))
        .unwrap()
        .to_string();
    assert!(!text.contains("private") && !text.contains("abcdef01"));
}

#[test]
fn missed_call_times_parse_only_the_stored_format() {
    assert_eq!(stored_time("1970-01-02T00:00:01Z"), Some(86_401));
    assert_eq!(stored_time("2026-12-23T09:36:20Z"), Some(1_798_018_580));
    for bad in [
        "",
        "2026-12-23",
        "2026-12-23T09:36Z",
        "2026-12-23T25:00:00Z",
        "2026-12-23T09:36:20",
    ] {
        assert_eq!(stored_time(bad), None, "{bad}");
    }
}
