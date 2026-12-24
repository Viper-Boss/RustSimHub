// SPDX-License-Identifier: AGPL-3.0-only
//! Opt-in re-registration. Only observed, enabled, idle radios are eligible.
//! Never enable a modem, select a PLMN, change data settings or restart a service.
use super::{checked, collect_modem, command, sim_key, Result, BASE};
use serde_json::{json, Value};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const BACKOFF: [u64; 3] = [180, 300, 900];

fn enabled() -> bool {
    checked(
        &Path::new(BASE).join("registration-recovery.enabled"),
        0,
        0o600,
    )
    .is_ok_and(|b| b == b"RustSimHub.HomeRegistration.v1\n")
}

#[derive(Default)]
pub(super) struct Monitor {
    sim: String,
    modem: String,
    last: Option<Instant>,
    since: Option<Instant>,
    healthy: Option<Instant>,
    attempts: usize,
    phase: &'static str,
}

impl Monitor {
    pub fn interrupted(&mut self) {
        self.last = None;
        self.since = None;
        self.healthy = None;
        self.phase = "inhibited";
    }

    pub fn attempted(&self) -> bool {
        self.attempts != 0
    }

    pub fn status(&self) -> Value {
        json!({"phase": self.phase, "attempts": self.attempts})
    }

    pub fn tick(&mut self, radio: &Value, sim: &str, modem: &str, salt: &str) {
        if !enabled() {
            self.interrupted();
            self.phase = "disabled";
            return;
        }
        self.advance(Instant::now(), radio, sim, modem, || {
            let (path, info) = collect_modem().ok()?;
            if path != modem || sim_key(&info, salt).ok()? != sim {
                return None;
            }
            guarded_request(modem, &info, enabled, |args| {
                command("/usr/bin/mmcli", args, None)
            })
        });
    }

    fn advance(
        &mut self,
        now: Instant,
        radio: &Value,
        sim: &str,
        modem: &str,
        request: impl FnOnce() -> Option<bool>,
    ) {
        if self.sim != sim || self.modem != modem {
            self.interrupted();
            if self.sim != sim {
                self.attempts = 0;
            }
            self.sim = sim.into();
            self.modem = modem.into();
        }
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) > Duration::from_secs(45))
        {
            self.interrupted();
        }
        self.last = Some(now);
        if sim.is_empty() || modem.is_empty() || radio["available"] != true {
            self.interrupted();
            return;
        }
        if matches!(radio["registration"].as_str(), Some("home" | "roaming"))
            && matches!(radio["state"].as_str(), Some("registered" | "connected"))
        {
            self.since = None;
            if now.saturating_duration_since(*self.healthy.get_or_insert(now))
                >= Duration::from_secs(60)
            {
                self.attempts = 0;
            }
            self.phase = "registered";
            return;
        }
        if radio["state"] != "enabled" || radio["registration"] != "idle" {
            self.interrupted();
            return;
        }
        self.healthy = None;
        let Some(delay) = BACKOFF.get(self.attempts) else {
            self.phase = "exhausted";
            return;
        };
        if now.saturating_duration_since(*self.since.get_or_insert(now))
            < Duration::from_secs(*delay)
        {
            self.phase = if self.attempts == 0 {
                "observing"
            } else {
                "backoff"
            };
            return;
        }
        // Even a timeout consumes the attempt: the modem may have acted.
        self.since = Some(now);
        match request() {
            None => self.phase = "inhibited",
            Some(accepted) => {
                self.attempts += 1;
                self.phase = if accepted { "requested" } else { "unconfirmed" };
            }
        }
    }
}

fn terminal_objects(output: &str, calls: bool) -> bool {
    let (none, prefix, limit) = if calls {
        (
            "No calls were found",
            "/org/freedesktop/ModemManager1/Call/",
            64,
        )
    } else {
        (
            "No sms messages were found",
            "/org/freedesktop/ModemManager1/SMS/",
            4096,
        )
    };
    let text = output.trim();
    if text
        .strip_suffix('.')
        .unwrap_or(text)
        .eq_ignore_ascii_case(none)
    {
        return true;
    }
    !text.is_empty()
        && text.lines().enumerate().all(|(index, line)| {
            let mut fields = line.split_whitespace();
            index < limit
                && fields
                    .next()
                    .and_then(|p| p.strip_prefix(prefix))
                    .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
                && if calls {
                    matches!(fields.next(), Some("incoming" | "outgoing"))
                        && fields.next() == Some("(terminated)")
                } else {
                    matches!(fields.next(), Some("(sent)" | "(received)"))
                }
                && fields.next().is_none()
        })
}

// None means a guard blocked the action. A response only confirms submission,
// never successful registration. The next independent sample verifies that.
fn guarded_request(
    modem: &str,
    info: &Value,
    allowed: impl Fn() -> bool,
    mut run: impl FnMut(&[&str]) -> Result<String>,
) -> Option<bool> {
    let idle = |sample: &Value| {
        sample["modem"]["generic"]["state"] == "enabled"
            && sample["modem"]["3gpp"]["registration-state"] == "idle"
    };
    let sim = info["modem"]["generic"]["sim"].as_str()?;
    if !idle(info)
        || !terminal_objects(
            &run(&["-m", modem, "--messaging-list-sms", "--timeout=2"]).ok()?,
            false,
        )
        || !terminal_objects(
            &run(&["-m", modem, "--voice-list-calls", "--timeout=2"]).ok()?,
            true,
        )
    {
        return None;
    }
    let latest: Value =
        serde_json::from_str(&run(&["-m", modem, "-J", "--timeout=2"]).ok()?).ok()?;
    if !idle(&latest) || latest["modem"]["generic"]["sim"] != sim || !allowed() {
        return None;
    }
    Some(run(&["-m", modem, "--3gpp-register-home", "--timeout=3"]).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> Value {
        json!({"available":true,"state":"enabled","registration":"idle"})
    }

    #[test]
    fn bounded_recovery_and_verified_reset() {
        let mut monitor = Monitor::default();
        let start = Instant::now();
        let mut requests = Vec::new();
        for seconds in (0..=3000).step_by(15) {
            monitor.advance(
                start + Duration::from_secs(seconds),
                &idle(),
                "sim",
                "modem",
                || {
                    requests.push(seconds);
                    Some(false)
                },
            );
        }
        assert_eq!(requests, [180, 480, 1380]);
        assert_eq!(monitor.phase, "exhausted");
        for seconds in [3015, 3045, 3075] {
            monitor.advance(
                start + Duration::from_secs(seconds),
                &json!({"available":true,"state":"registered","registration":"home"}),
                "sim",
                "modem",
                || panic!(),
            );
        }
        assert!(!monitor.attempted());
    }

    #[test]
    fn manual_disable_denial_sim_change_and_missing_samples_restart_observation() {
        let start = Instant::now();
        let mut monitor = Monitor::default();
        for (state, reg) in [
            ("locked", "idle"),
            ("disabled", "idle"),
            ("enabled", "denied"),
            ("enabled", "searching"),
        ] {
            for seconds in (0..=300).step_by(15) {
                monitor.advance(
                    start + Duration::from_secs(seconds),
                    &json!({"available":true,"state":state,"registration":reg}),
                    "sim",
                    "modem",
                    || panic!(),
                );
            }
        }
        for seconds in (315..=480).step_by(15) {
            monitor.advance(
                start + Duration::from_secs(seconds),
                &idle(),
                "sim",
                "modem",
                || panic!(),
            );
        }
        for seconds in (495..=660).step_by(15) {
            monitor.advance(
                start + Duration::from_secs(seconds),
                &idle(),
                "other",
                "modem",
                || panic!(),
            );
        }
        monitor.advance(
            start + Duration::from_secs(900),
            &idle(),
            "other",
            "modem",
            || panic!(),
        );
        assert!(!monitor.attempted());
    }

    #[test]
    fn guarded_request_rejects_active_calls_sms_ambiguity_and_last_moment_changes() {
        let info = json!({"modem":{"generic":{"state":"enabled","sim":"sim1"},"3gpp":{"registration-state":"idle"}}});
        let calls = "/org/freedesktop/ModemManager1/Call/3 incoming (terminated)";
        let sms = "/org/freedesktop/ModemManager1/SMS/42 (received)";
        for mode in 0..9 {
            let mut requests = 0;
            let outcome = guarded_request(
                "modem",
                &info,
                || mode != 1,
                |args| match args[2] {
                    "--messaging-list-sms" => match mode {
                        2 => Ok(sms.replace("received", "sending")),
                        3 => Ok("".into()),
                        4 => Err("timeout".into()),
                        _ => Ok(sms.into()),
                    },
                    "--voice-list-calls" => match mode {
                        5 => Ok(calls.replace("terminated", "ringing-in")),
                        6 => Ok(format!("{calls}\ninvalid")),
                        _ => Ok(calls.into()),
                    },
                    "-J" => match mode {
                        7 => Ok(info.to_string().replace("sim1", "sim2")),
                        8 => Ok(info.to_string().replace("enabled", "disabled")),
                        _ => Ok(info.to_string()),
                    },
                    "--3gpp-register-home" => {
                        requests += 1;
                        Ok(String::new())
                    }
                    _ => panic!(),
                },
            );
            assert_eq!(requests, usize::from(mode == 0));
            assert_eq!(outcome, (mode == 0).then_some(true));
        }
        assert!(terminal_objects("No calls were found.", true));
        assert!(terminal_objects("No sms messages were found", false));
    }
}
