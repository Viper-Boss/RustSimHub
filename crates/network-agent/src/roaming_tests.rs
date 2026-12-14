// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
const A: &str = "10000000-0000-4000-8000-000000000001";
const B: &str = "10000000-0000-4000-8000-000000000002";
const NORMAL: &str = "3gnet\nno\nno\nyes\nsaved\n";

fn probe(entries: &[(&str, &str, &str)]) -> Eligibility {
    let mut calls = 0;
    inspect(|args| {
        calls += 1;
        assert!(calls <= 1 + entries.len());
        match args {
            ["-t", "-f", "UUID,TYPE,ACTIVE", "connection", "show"] => Ok(entries
                .iter()
                .map(|(id, active, _)| format!("{id}:gsm:{active}\n"))
                .collect()),
            ["-g", _, "connection", "show", "uuid", id] => Ok(entries
                .iter()
                .find(|row| row.0 == *id)
                .unwrap()
                .2
                .to_string()),
            _ => panic!("Unexpected network operation"),
        }
    })
    .unwrap()
}

#[test]
fn reads_only_disconnected_saved_manual_data() {
    assert!(matches!(probe(&[]), Eligibility::Unavailable(_)));
    let Eligibility::Ready(p) = probe(&[(A, "no", NORMAL)]) else {
        panic!("missing saved profile")
    };
    assert!(p.home_only);
    assert_eq!(p.uuid, A);
    assert!(matches!(
        probe(&[(A, "yes", NORMAL)]),
        Eligibility::Unavailable(_)
    ));
    assert!(matches!(
        probe(&[(A, "no", NORMAL), (B, "no", NORMAL)]),
        Eligibility::Unavailable(_)
    ));
    for row in [
        "3gnet\nno\nyes\nyes\nsaved",
        "3gnet\nyes\nno\nyes\nsaved",
        "--\nno\nno\nyes\nsaved",
        "3gnet\nno\nno\nyes\n",
        "3gnet\nno\nno\nyes\nsaved\nextra",
        &format!(
            "3gnet\nno\nno\nyes\n{}",
            crate::mobile_data::TEMP_PROFILE_NAME
        ),
    ] {
        assert!(matches!(
            probe(&[(A, "no", row)]),
            Eligibility::Unavailable(_)
        ));
    }
}

#[test]
fn special_profiles_are_never_roaming_targets() {
    for apn in [
        "IMS.mnc001.mcc460.gprs",
        "sos",
        "mms",
        "a-XCAP",
        "voice",
        "fota",
    ] {
        let special = format!("{apn}\nno\nno\nyes\nspecial");
        assert!(matches!(
            probe(&[(A, "no", &special)]),
            Eligibility::Unavailable(_)
        ));
        assert!(matches!(
            probe(&[(A, "yes", &special), (B, "no", NORMAL)]),
            Eligibility::Unavailable(_)
        ));
        let Eligibility::Ready(p) = probe(&[(A, "no", &special), (B, "no", NORMAL)]) else {
            panic!("ordinary data not found")
        };
        assert_eq!(p.uuid, B);
    }
}

#[test]
fn sim_or_apn_change_invalidates_snapshot() {
    let mut monitor = Monitor::new();
    monitor.updated = Some(Instant::now());
    monitor.observed_sim = "sim-one".to_string();
    assert!(monitor.fresh("sim-one"));
    assert!(!monitor.fresh("sim-two"));
    assert!(!monitor.fresh(""));
    let Eligibility::Ready(p) = probe(&[(A, "no", NORMAL)]) else {
        panic!()
    };
    let Eligibility::Ready(q) = probe(&[(A, "no", "another\nno\nno\nyes\nsaved")]) else {
        panic!()
    };
    assert!(!p.matches(&q));
    assert_ne!(p.version("sim-one"), p.version("sim-two"));
    assert_ne!(p.version("sim-one"), q.version("sim-one"));
    let Eligibility::Ready(r) = probe(&[(A, "no", "3gnet\nno\nno\nno\nsaved")]) else {
        panic!()
    };
    assert!(p.matches(&r));
    assert_eq!(p.version("sim-one"), r.version("sim-one"));
}

#[test]
fn saved_permission_requires_the_same_sim_uuid_and_apn() {
    let Eligibility::Ready(p) = probe(&[(A, "no", NORMAL)]) else {
        panic!()
    };
    let saved = serde_json::to_vec(&p.permit("sim-one")).unwrap();
    let permit: Permit = serde_json::from_slice(&saved).unwrap();
    assert!(permit == p.permit("sim-one"));
    assert!(permit != p.permit("sim-two"));
    for (id, row) in [(B, NORMAL), (A, "another\nno\nno\nyes\nsaved")] {
        let Eligibility::Ready(changed) = probe(&[(id, "no", row)]) else {
            panic!()
        };
        assert!(permit != changed.permit("sim-one"));
    }
    let legacy = json!({"profile": A, "sim": "sim-one"});
    assert!(serde_json::from_value::<Permit>(legacy).is_err());
}
