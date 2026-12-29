// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use std::cell::{Cell, RefCell};

const BOOT: &str = "00000000-0000-4000-8000-000000000001";
const OTHER_BOOT: &str = "00000000-0000-4000-8000-000000000002";
const PROFILE: &str = "00000000-0000-4000-8000-000000000003";
const SPECIAL: &str = "00000000-0000-4000-8000-000000000004";
const FIRST: &str = "00000000-0000-4000-8000-000000000005";
const SECOND: &str = "00000000-0000-4000-8000-000000000006";
const SIM: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER_SIM: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const DEVICE: &str = "wwan0qmi0";
const UNICOM: &str = "46001";
const TELECOM: &str = "46011";

struct Fake<'a> {
    profile: Option<String>,
    enabled: bool,
    autoconnect: bool,
    eps: bool,
    forced_network: bool,
    special: Option<bool>,
    device_count: usize,
    sim: &'a str,
    operator: Option<&'a str>,
    home: bool,
    quota_iface: Option<&'a str>,
    blocked: bool,
    read_clock: Cell<u64>,
    journal: Vec<Ledger>,
    writes: Vec<Vec<String>>,
    fail_save: bool,
    fail_activate: bool,
}

impl Default for Fake<'_> {
    fn default() -> Self {
        Self {
            profile: Some(PROFILE.to_owned()),
            enabled: false,
            autoconnect: false,
            eps: false,
            forced_network: false,
            special: None,
            device_count: 1,
            sim: SIM,
            operator: Some(UNICOM),
            home: true,
            quota_iface: Some("wwan0"),
            blocked: false,
            read_clock: Cell::new(1000),
            journal: Vec::new(),
            writes: Vec::new(),
            fail_save: false,
            fail_activate: false,
        }
    }
}

impl Fake<'_> {
    fn command(&mut self, args: &[&str]) -> Result<String> {
        let value = match args {
            ["-t", "--escape", "no", "-f", "UUID,TYPE,ACTIVE,DEVICE", "connection", "show"] => {
                let mut listing = "fixture-wifi:wifi:yes:wlan0\n".to_owned();
                if let Some(id) = self.profile.as_deref() {
                    if self.enabled {
                        listing.push_str(&format!("{id}:gsm:yes:{DEVICE}\n"));
                    } else {
                        listing.push_str(&format!("{id}:gsm:no:\n"));
                    }
                }
                if let Some(active) = self.special {
                    if active {
                        listing.push_str(&format!("{SPECIAL}:gsm:yes:{DEVICE}\n"));
                    } else {
                        listing.push_str(&format!("{SPECIAL}:gsm:no:\n"));
                    }
                }
                listing
            }
            ["-t", "--escape", "no", "-f", "DEVICE,TYPE", "device", "status"] => {
                let mut listing = format!("wlan0:wifi\n{DEVICE}:gsm\n");
                if self.device_count > 1 {
                    listing.push_str("cdc-wdm1:gsm\n");
                }
                listing
            }
            ["-g", "GENERAL.STATE,GENERAL.CON-UUID", "device", "show", DEVICE] => {
                if self.enabled {
                    format!("100 (connected)\n{}\n", self.profile.as_deref().unwrap())
                } else {
                    "30 (disconnected)\n\n".to_owned()
                }
            }
            ["-g", _, "connection", "show", "uuid", SPECIAL] => {
                "IMS.mnc001.mcc460.gprs\n".to_owned()
            }
            ["-g", _, "connection", "show", "uuid", id] if Some(*id) == self.profile.as_deref() => {
                let autoconnect = if self.autoconnect { "yes" } else { "no" };
                let eps = if self.eps { "yes" } else { "no" };
                let network = if self.forced_network { UNICOM } else { "" };
                let (apn, sim_operator) = if *id == PROFILE {
                    (UNICOM_APN, "")
                } else {
                    let operator = self.operator.unwrap();
                    (default_apn(operator).unwrap(), operator)
                };
                // This mirrors nmcli's empty lines for unset string properties.
                format!(
                    "{apn}\nno\n{autoconnect}\nyes\n{eps}\n{network}\n{sim_operator}\n{DEVICE}\n"
                )
            }
            ["-w", "3", "connection", operation @ ("add" | "up" | "down"), ..] => {
                let consumed = self.journal.last().unwrap();
                assert!(consumed.outcome == Some(Outcome::Unknown));
                self.writes
                    .push(args.iter().map(|value| (*value).to_owned()).collect());
                match *operation {
                    "add" => {
                        assert!(self.profile.is_none());
                        let operator = self.operator.unwrap();
                        for pair in [
                            ["save", "no"],
                            ["type", "gsm"],
                            ["ifname", DEVICE],
                            ["connection.autoconnect", "no"],
                            ["gsm.auto-config", "no"],
                            ["gsm.apn", default_apn(operator).unwrap()],
                            ["gsm.home-only", "yes"],
                            ["gsm.initial-eps-bearer-configure", "no"],
                            ["gsm.sim-operator-id", operator],
                        ] {
                            assert!(args.windows(2).any(|window| window == pair));
                        }
                        self.profile = Some(consumed.seen.last().unwrap().clone());
                    }
                    "up" => {
                        assert_eq!(
                            &args[4..],
                            ["uuid", self.profile.as_deref().unwrap(), "ifname", DEVICE]
                        );
                        if self.fail_activate {
                            return Err("synthetic transport timeout".into());
                        }
                        self.enabled = true;
                    }
                    "down" => {
                        assert_eq!(&args[4..], ["uuid", self.profile.as_deref().unwrap()]);
                        self.enabled = false;
                    }
                    _ => unreachable!(),
                }
                String::new()
            }
            _ => panic!("unexpected synthetic NM command {args:?}"),
        };
        Ok(value)
    }
}

fn sample(monitor: &mut Monitor, fake: &RefCell<Fake<'_>>, request: Option<Request>) -> Value {
    let fallback = fake.borrow().operator.filter(|_| fake.borrow().home);
    let guard = Guard {
        quota_enabled: true,
        blocked: fake.borrow().blocked,
        measured_interfaces: &["wwan0".to_owned()],
        idle_gsm: None,
    };
    monitor.update(
        SIM,
        fallback,
        request,
        guard,
        &mut Io {
            nm: &mut |args| fake.borrow_mut().command(args),
            clock: &|| Ok(fake.borrow().read_clock.get()),
            radio: &mut || {
                let fake = fake.borrow();
                Ok(Radio {
                    sim: fake.sim.to_owned(),
                    home: fake.home,
                    operator: fake.operator.map(str::to_owned),
                    data_interface: fake.quota_iface.map(str::to_owned),
                })
            },
            save: &mut |ledger| {
                if fake.borrow().fail_save {
                    return Err("synthetic disk failure".into());
                }
                fake.borrow_mut().journal.push(ledger.clone());
                Ok(())
            },
        },
    )
}

fn request(readout: &Value, id: &str, enabled: bool) -> Request {
    Request {
        request_id: id.into(),
        boot_id: BOOT.into(),
        expires_uptime_ms: 10_000,
        version: readout["version"].as_str().unwrap().into(),
        enabled,
    }
}

#[test]
fn configured_profile_is_observed_then_switched_once_and_never_replayed_after_restart() {
    let mut monitor = Monitor::with_ledger(Some(Ledger::new(BOOT)));
    let fake = RefCell::new(Fake {
        special: Some(false),
        ..Fake::default()
    });
    let off = sample(&mut monitor, &fake, None);
    assert_eq!(off["enabled"], false);
    assert!(fake.borrow().writes.is_empty());
    assert!(off["request_id"].is_null());
    let on = sample(&mut monitor, &fake, Some(request(&off, FIRST, true)));
    assert_eq!(on["enabled"], true);
    assert_eq!(on["request_id"], FIRST);
    assert_eq!(on["state"], "applied");
    assert_ne!(on["version"], off["version"]);
    assert!(!on.to_string().contains(PROFILE));
    assert_eq!(fake.borrow().writes.len(), 1);
    let saved = fake.borrow().journal.last().cloned();
    let mut resumed = Monitor::with_ledger(saved);
    assert_eq!(
        sample(&mut resumed, &fake, Some(request(&on, FIRST, false))),
        on
    );
    let off_again = sample(&mut resumed, &fake, Some(request(&on, SECOND, false)));
    assert_eq!(off_again["enabled"], false);
    assert_eq!(off_again["state"], "applied");
    assert_ne!(off_again["version"], off["version"]);
    assert_eq!(
        sample(&mut resumed, &fake, Some(request(&off_again, FIRST, true))),
        off_again
    );
    assert_eq!(
        fake.borrow()
            .writes
            .iter()
            .map(|cmd| cmd[3].as_str())
            .collect::<Vec<_>>(),
        ["up", "down"]
    );
}

#[test]
fn supported_home_carriers_create_a_temporary_profile_only_after_explicit_on() {
    for (operator, apn) in [(UNICOM, "3gnet"), (TELECOM, "ctnet")] {
        let mut monitor = Monitor::with_ledger(Some(Ledger::new(BOOT)));
        let fake = RefCell::new(Fake {
            profile: None,
            operator: Some(operator),
            ..Fake::default()
        });
        let off = sample(&mut monitor, &fake, None);
        assert_eq!(off["available"], true);
        assert_eq!(off["enabled"], false);
        assert!(fake.borrow().profile.is_none());
        let unchanged = sample(&mut monitor, &fake, Some(request(&off, FIRST, false)));
        assert_eq!(unchanged["state"], "applied");
        assert!(fake.borrow().profile.is_none());
        let on = sample(&mut monitor, &fake, Some(request(&unchanged, SECOND, true)));
        assert_eq!(on["enabled"], true);
        assert_eq!(on["state"], "applied");
        assert_eq!(fake.borrow().profile.as_deref(), Some(SECOND));
        assert_eq!(
            fake.borrow()
                .writes
                .iter()
                .map(|cmd| cmd[3].as_str())
                .collect::<Vec<_>>(),
            ["add", "up"]
        );
        assert!(fake.borrow().writes[0]
            .windows(2)
            .any(|pair| pair == ["gsm.apn", apn]));
    }
}

#[test]
fn telecom_roaming_without_a_profile_has_no_candidate() {
    let mut monitor = Monitor::with_ledger(Some(Ledger::new(BOOT)));
    let fake = RefCell::new(Fake {
        profile: None,
        operator: Some(TELECOM),
        home: false,
        ..Fake::default()
    });
    assert_eq!(sample(&mut monitor, &fake, None)["available"], false);
    assert!(fake.borrow().writes.is_empty());
}

#[test]
fn wrong_sim_home_registration_quota_or_competing_bearer_never_get_a_command() {
    for mut fake in [
        Fake {
            special: Some(true),
            ..Fake::default()
        },
        Fake {
            autoconnect: true,
            ..Fake::default()
        },
        Fake {
            eps: true,
            ..Fake::default()
        },
        Fake {
            forced_network: true,
            ..Fake::default()
        },
        Fake {
            device_count: 2,
            ..Fake::default()
        },
        Fake {
            profile: None,
            operator: Some("46000"),
            ..Fake::default()
        },
    ] {
        let profile =
            eligible_profile(&mut |args| fake.command(args), Some("46000"), None).unwrap();
        assert!(profile.is_none());
        assert!(fake.writes.is_empty());
    }
    for denied in [
        Fake {
            home: false,
            ..Fake::default()
        },
        Fake {
            blocked: true,
            ..Fake::default()
        },
        Fake {
            quota_iface: Some("wwan1"),
            ..Fake::default()
        },
        Fake {
            sim: OTHER_SIM,
            ..Fake::default()
        },
    ] {
        let mut monitor = Monitor::with_ledger(Some(Ledger::new(BOOT)));
        let f = RefCell::new(denied);
        let off = sample(&mut monitor, &f, None);
        let result = sample(&mut monitor, &f, Some(request(&off, FIRST, true)));
        assert_eq!(result["state"], "rejected");
        assert!(f.borrow().writes.is_empty());
    }
}

#[test]
fn expiry_bad_version_and_disk_errors_never_activate_and_ambiguous_activation_never_retries() {
    let mut monitor = Monitor::with_ledger(Some(Ledger::new(BOOT)));
    let f = RefCell::new(Fake::default());
    let off = sample(&mut monitor, &f, None);
    let mut wrong_boot = request(&off, FIRST, true);
    wrong_boot.boot_id = OTHER_BOOT.to_owned();
    assert_eq!(sample(&mut monitor, &f, Some(wrong_boot)), off);
    let mut expired = request(&off, FIRST, true);
    expired.expires_uptime_ms = 1000;
    assert_eq!(sample(&mut monitor, &f, Some(expired)), off);
    let mut stale = request(&off, FIRST, true);
    stale.version = SIM.to_owned();
    let rejected = sample(&mut monitor, &f, Some(stale));
    assert_eq!(rejected["state"], "rejected");
    f.borrow_mut().fail_save = true;
    assert_eq!(
        sample(&mut monitor, &f, Some(request(&rejected, SECOND, true)))["available"],
        false
    );
    assert!(f.borrow().writes.is_empty());
    f.borrow_mut().fail_save = false;
    f.borrow_mut().fail_activate = true;
    let unknown = sample(&mut monitor, &f, Some(request(&rejected, SECOND, true)));
    assert_eq!(unknown["state"], "unknown");
    assert_eq!(unknown["enabled"], false);
    let mut resumed = Monitor::with_ledger(f.borrow().journal.last().cloned());
    sample(&mut resumed, &f, Some(request(&unknown, SECOND, true)));
    assert_eq!(f.borrow().writes.len(), 1);
}

#[test]
fn private_journal_reloads_in_the_same_boot_and_does_not_authorize_another_boot() {
    let dir = tempfile::tempdir().unwrap();
    let uid = rustix::process::geteuid().as_raw();
    let path = dir.path().to_str().unwrap();
    let ledger = Ledger::new(BOOT).remember(FIRST, Outcome::Unknown);
    publish(path, JOURNAL, &ledger, 0o600).unwrap();
    let loaded = Ledger::load(dir.path(), uid, BOOT).unwrap();
    assert_eq!(loaded.seen, [FIRST]);
    assert!(loaded.outcome == Some(Outcome::Unknown));
    let fresh = Ledger::load(dir.path(), uid, OTHER_BOOT).unwrap();
    assert!(fresh.seen.is_empty());
    assert!(fresh.outcome.is_none());
}

#[test]
fn idle_refresh_skips_two_queries_but_never_reuses_state_for_actions() {
    let mut monitor = Monitor::with_ledger(Some(Ledger::new(BOOT)));
    let fake = RefCell::new(Fake::default());
    let reads = Cell::new(0);
    let mut nm = |args: &[&str]| {
        reads.set(reads.get() + 1);
        fake.borrow_mut().command(args)
    };
    let mut io = Io {
        nm: &mut nm,
        radio: &mut || panic!("ambiguous modems must not reach activation"),
        clock: &|| Ok(1000),
        save: &mut |_| Ok(()),
    };
    let mut refresh = |idle, req| {
        monitor.sample(
            SIM,
            Some(UNICOM),
            req,
            Guard {
                quota_enabled: false,
                blocked: false,
                measured_interfaces: &[],
                idle_gsm: idle,
            },
            &mut io,
        )
    };
    let off = refresh(Some(DEVICE), None);
    assert_eq!(off["enabled"], false);
    assert_eq!(reads.get(), 2); // listing and profile, no separate device probes
    assert_eq!(refresh(Some(DEVICE), None), off);
    assert_eq!(reads.get(), 2);
    fake.borrow_mut().enabled = true;
    assert_eq!(refresh(None, None)["enabled"], true);
    assert_eq!(reads.get(), 6); // link transition bypassed the 10 s cache
    fake.borrow_mut().enabled = false;
    assert_eq!(refresh(Some(DEVICE), None), off);
    fake.borrow_mut().device_count = 2;
    let rejected = refresh(Some(DEVICE), Some(request(&off, FIRST, true)));
    assert_eq!(rejected["state"], "rejected");
    assert!(fake.borrow().writes.is_empty());
}

#[test]
fn idle_hint_does_not_override_an_active_profile_or_hide_a_second_modem() {
    let mut fake = Fake {
        enabled: true,
        device_count: 2,
        ..Fake::default()
    };
    let profile =
        eligible_profile(&mut |args| fake.command(args), Some(UNICOM), Some(DEVICE)).unwrap();
    assert!(profile.is_none());
}
