// SPDX-License-Identifier: AGPL-3.0-only
//! The restricted Core only receives a closed vocabulary from the local probe.
//! No radio I/O is performed on the modem observer or request threads.
use super::{LineEpoch, Radio};
use serde_json::{json, Value};
use std::{
    io::Read,
    os::unix::net::UnixStream,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub(crate) struct Cache(Arc<Mutex<State>>);
#[derive(Default)]
struct State {
    key: Option<(LineEpoch, Option<String>, bool, Vec<&'static str>)>,
    generation: u64,
    busy: bool,
    first_registration: Option<u64>,
    sample: Option<(Instant, &'static str)>,
    last: Option<Instant>,
    failures: u8,
}
fn read_probe() -> std::io::Result<String> {
    let s = UnixStream::connect("/run/rustsimhub-ims.sock")?;
    s.set_read_timeout(Some(Duration::from_secs(49)))?;
    let mut body = String::new();
    s.take(32).read_to_string(&mut body)?;
    Ok(body)
}
fn decode(input: &str) -> &'static str {
    [
        "volte",
        "vowifi",
        "unregistered",
        "registering",
        "no_imsa",
        "unavailable",
    ]
    .into_iter()
    .find(|&v| v == input.trim())
    .unwrap_or("error")
}
impl State {
    fn reset(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
    }
    fn due(&self, force: bool) -> bool {
        let seconds = if force {
            15
        } else {
            match self.failures {
                0 => 300,
                1 => 30,
                2 => 90,
                _ => 300,
            }
        };
        self.key.is_some()
            && !self.busy
            && self
                .last
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(seconds))
    }
    fn finish(&mut self, generation: u64, result: &'static str) {
        if self.generation != generation {
            return;
        }
        self.busy = false;
        if self.first_registration.is_none() && matches!(result, "volte" | "vowifi" | "unavailable")
        {
            self.first_registration = crate::device_health::uptime();
        }
        self.failures = if matches!(result, "volte" | "vowifi" | "unregistered") {
            0
        } else {
            self.failures.saturating_add(1)
        };
        self.sample = Some((Instant::now(), result));
    }
}
impl Cache {
    pub(super) fn first_registration(&self, line: LineEpoch) -> Option<u64> {
        let state = self.0.lock().ok()?;
        (state.key.as_ref()?.0 == line).then_some(state.first_registration)?
    }

    pub(super) fn clear(&self) {
        if let Ok(mut s) = self.0.lock() {
            s.reset();
        }
    }
    pub(super) fn observe(&self, line: LineEpoch, radio: &Radio) {
        let mut s = match self.0.lock() {
            Ok(s) => s,
            Err(_) => return,
        };
        if !matches!(radio.registration, Some("home" | "roaming")) {
            if s.key.is_some() {
                s.reset();
            }
            return;
        }
        let key = (
            line,
            radio.operator_code.clone(),
            radio.registration == Some("roaming"),
            radio.access_technologies.clone(),
        );
        if s.key.as_ref() != Some(&key) {
            s.reset();
            s.key = Some(key);
        }
        self.start(&mut s, false);
    }
    fn start(&self, s: &mut State, force: bool) {
        if !s.due(force) {
            return;
        }
        s.busy = true;
        s.last = Some(Instant::now());
        let generation = s.generation;
        let pending = self.clone();
        if std::thread::Builder::new()
            .name("ims-check".into())
            .spawn(move || {
                let result = decode(&read_probe().unwrap_or_default());
                if let Ok(mut state) = pending.0.lock() {
                    state.finish(generation, result);
                }
            })
            .is_err()
        {
            s.finish(generation, "error");
        }
    }
    pub(crate) fn get(&self, line: LineEpoch, force: bool) -> Option<Value> {
        let mut s = self.0.lock().ok()?;
        let key = s.key.as_ref()?;
        if key.0 != line {
            return None;
        }
        let roaming = key.2;
        self.start(&mut s, force);
        let (result, age) = s
            .sample
            .map_or(("checking", 0), |(t, r)| (r, t.elapsed().as_secs()));
        if age > 360 {
            return None;
        }
        Some(
            json!({"result":result,"age_secs":age,"line_epoch":line.0,"checking":s.busy,"roaming":roaming}),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn epoch_and_backoff() {
        let mut s = State {
            key: Some((LineEpoch(1), None, false, vec![])),
            ..State::default()
        };
        assert!(s.due(false));
        s.last = Some(Instant::now() - Duration::from_secs(31));
        s.finish(0, "error");
        assert!(s.due(false));
        s.finish(0, "volte");
        assert!(!s.due(false) && s.due(true));
        s.reset();
        s.finish(0, "volte");
        assert!(s.sample.is_none() && !s.due(true));
        assert_eq!(decode("volte\nerror"), "error");
        assert_eq!(decode("no_imsa\n"), "no_imsa");
    }
}
