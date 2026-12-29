// SPDX-License-Identifier: AGPL-3.0-only
//! Real Auth and Store, a synthetic owner and an app-side signer. No modem,
//! no socket; every key, code and message is synthetic.
use super::*;
use ed25519_dalek::{Signer, SigningKey};
use rustsimhub_airsim::{base64url, canonical, decode_base64url, seal_registration, sign};
use rustsimhub_auth::Identity;
use rustsimhub_storage::{IncomingSms, LineObservation, Store};
use std::os::unix::fs::PermissionsExt;
use x25519_dalek::{PublicKey, StaticSecret};

const PEER: &str = "192.168.1.20";

fn fresh_nonce() -> String {
    format!(
        "{:016x}{:016x}",
        getrandom::u64().unwrap(),
        getrandom::u64().unwrap()
    )
}

#[tokio::test]
async fn pcm_active_pulses_check_selected_call_without_relisting_history() {
    let mut f = fixture();
    f.active_pcm_call().await;
    let opened = f.pcm_open().await.unwrap();
    let pulse = || AuthCommand::AirsimPcmPulse {
        ticket: opened["ticket"].as_str().unwrap().into(),
        close: false,
    };
    assert_eq!(f.ask(pulse()).await.unwrap()["active"], true);
    let reads = f.calls.with(|m| m.status_reads);
    for _ in 0..4 {
        assert_eq!(f.ask(pulse()).await.unwrap()["active"], true);
    }
    assert_eq!(
        f.calls.with(|m| m.status_reads),
        reads,
        "active media must not re-list historical calls on every pulse"
    );
    f.calls.set("call-1", 5);
    assert!(
        f.ask(pulse()).await.is_err(),
        "selected MM state is still authoritative"
    );
}

#[tokio::test]
async fn pcm_issued_link_still_closes_on_selected_call_loss_or_source_revocation() {
    for mode in 0..4 {
        let mut f = fixture();
        f.active_pcm_call().await;
        let opened = f.pcm_open().await.unwrap();
        let pulse = || AuthCommand::AirsimPcmPulse {
            ticket: opened["ticket"].as_str().unwrap().into(),
            close: false,
        };
        assert_eq!(f.ask(pulse()).await.unwrap()["active"], true);
        match mode {
            0 => f.calls.set("call-1", 7),
            1 => f.calls.set("call-1", 5),
            2 => f.calls.with(|m| m.unavailable = true),
            _ => {
                let key = Auth::gateway_public_key(
                    f.controller.inner.lock().unwrap().seed.as_ref().unwrap(),
                );
                f.auth.lock().unwrap().revoke(&f.owner, key).unwrap();
            }
        }
        assert!(f.ask(pulse()).await.is_err(), "issued mode {mode}");
    }
}

#[tokio::test]
async fn pcm_dialling_wait_is_finite_without_issuing_or_opening_media() {
    let mut f = fixture();
    f.pair().await;
    f.control(
        "POST",
        "/api/calls/dial",
        r#"{"number":"10010","operation_id":"pcm-wait"}"#,
    )
    .await;
    let opened = f.pcm_open().await.unwrap();
    f.controller
        .inner
        .lock()
        .unwrap()
        .pcm
        .as_mut()
        .unwrap()
        .expire_activation_for_test();
    f.calls.set("call-1", 4); // Becoming ACTIVE after the deadline cannot revive it.
    assert!(f
        .ask(AuthCommand::AirsimPcmPulse {
            ticket: opened["ticket"].as_str().unwrap().into(),
            close: false
        })
        .await
        .is_err());
    assert!(!f.calls.log().iter().any(|s| s == "issue_media"));
}

/// A phone whose audio broke reconnects to its own call at once, although the
/// gateway has not noticed yet that the old connection is dead.
#[tokio::test]
async fn pcm_call_bound_reconnect_takes_over_only_its_own_slot() {
    let mut f = fixture();
    f.active_pcm_call().await;
    let pulse = |opened: &Value| AuthCommand::AirsimPcmPulse {
        ticket: opened["ticket"].as_str().unwrap().into(),
        close: false,
    };
    let old = f.pcm_open().await.unwrap();
    assert_eq!(f.ask(pulse(&old)).await.unwrap()["active"], true);

    assert!(f.pcm_open().await.is_err(), "version 1 never takes over");
    assert!(f.pcm_open_call("call-2").await.is_err(), "another call");
    assert_eq!(
        f.ask(pulse(&old)).await.unwrap()["active"],
        true,
        "refused attempts leave the running link alone"
    );

    let new = f.pcm_open_call("call-1").await.unwrap();
    assert_ne!(new["session"], old["session"]);
    // The old link still holds the one media session: wait, do not fail.
    f.calls.with(|m| m.media_busy = true);
    let waiting = f.ask(pulse(&new)).await.unwrap();
    assert_eq!(waiting["waiting"], true);
    assert!(f.ask(pulse(&old)).await.is_err(), "the old ticket is dead");
    assert!(f
        .ask(AuthCommand::AirsimPcmPulse {
            ticket: old["ticket"].as_str().unwrap().into(),
            close: true
        })
        .await
        .is_err());
    f.calls.with(|m| m.media_busy = false);
    let active = f.ask(pulse(&new)).await.unwrap();
    assert_eq!(active["active"], true);
    assert_eq!(active["session"], new["session"]);
    assert!(!active["credentials"].is_null());

    // The wait is finite.
    let third = f.pcm_open_call("call-1").await.unwrap();
    f.calls.with(|m| m.media_busy = true);
    f.controller
        .inner
        .lock()
        .unwrap()
        .pcm
        .as_mut()
        .unwrap()
        .expire_handover_for_test();
    assert!(f.ask(pulse(&third)).await.is_err());
    f.calls.with(|m| m.media_busy = false);

    // Another phone's slot is never taken, nor is an ended call revived.
    let running = f.pcm_open_call("call-1").await.unwrap();
    let real = f.pcm_slot_owner("another-paired-phone");
    assert!(f.pcm_open_call("call-1").await.is_err());
    f.pcm_slot_owner(&real);
    assert_eq!(f.ask(pulse(&running)).await.unwrap()["active"], true);
    f.calls.set("call-1", 7);
    assert!(f.pcm_open_call("call-1").await.is_err());
}

#[tokio::test]
async fn pcm_reconnecting_while_ringing_does_not_extend_the_activation_deadline() {
    let mut f = fixture();
    f.active_pcm_call().await;
    f.calls.set("call-1", 1);
    f.pcm_open_call("call-1").await.unwrap();
    f.controller
        .inner
        .lock()
        .unwrap()
        .pcm
        .as_mut()
        .unwrap()
        .expire_activation_for_test();
    let again = f.pcm_open_call("call-1").await.unwrap();
    f.calls.set("call-1", 4);
    assert!(f
        .ask(AuthCommand::AirsimPcmPulse {
            ticket: again["ticket"].as_str().unwrap().into(),
            close: false
        })
        .await
        .is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pairing_the_same_phone_again_starts_afresh_but_not_during_its_call() {
    let mut f = fixture();
    f.client_id = Some("0f8fad5b-d9cb-469f-a165-70867728950e");
    assert_eq!(f.pair().await["status"], 200);
    f.receive(1, "for the first pairing");
    f.control(
        "POST",
        "/api/calls/dial",
        r#"{"number":"10010","operation_id":"op"}"#,
    )
    .await;
    let old = f.secret;
    f.secret = [0x43; 32];
    let busy = f.pair().await;
    assert_eq!(busy["status"], 409, "{busy}");
    assert_eq!(busy["body"]["error"], "call_in_progress");

    // It vanished without hanging up: once its lease lapsed it may pair again.
    f.controller
        .inner
        .lock()
        .unwrap()
        .call_book
        .lease
        .as_mut()
        .unwrap()
        .2 -= CallLeases::TTL_MS as i64;
    assert_eq!(f.pair().await["status"], 200);
    let (pairings, baselines) = {
        let inner = f.controller.inner.lock().unwrap();
        (inner.gateway.pairings().len(), inner.baselines.len())
    };
    assert_eq!((pairings, baselines), (1, 1));
    assert_eq!(
        f.control("GET", "/api/sms", "").await["body"],
        json!([]),
        "messages from before this pairing stay private"
    );
    let id = f.receive(2, "after pairing again");
    assert_eq!(
        f.control("GET", "/api/sms", "").await["body"][0]["delivery_id"],
        id
    );
    f.secret = old;
    assert_eq!(f.control("GET", "/api/health", "").await["status"], 401);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn call_times_operation_lookup_and_signal_come_from_what_core_observed() {
    let mut f = fixture();
    let line = f.store.handle().line_epoch().unwrap();
    let (stats, _guard) = crate::observer::test_radio_stats(line);
    f.controller = f
        .controller
        .clone()
        .with_metrics(Arc::new(Mutex::new(stats)));
    assert_eq!(f.pair().await["status"], 200);
    let health = f.control("GET", "/v1/health", "").await["body"].clone();
    assert_eq!(health["call_scoped_pcm_version"], 2);
    let signal = &health["sim_slots"][0]["signal"];
    assert!(signal["level"].as_u64().is_some_and(|l| l <= 4), "{signal}");
    assert!((now_ms() - signal["observed_at_ms"].as_i64().unwrap()).abs() < 15_000);

    f.control(
        "POST",
        "/api/calls/dial",
        r#"{"number":"10010","operation_id":"op-1"}"#,
    )
    .await;
    let route = "/api/calls/operation?operation_id=op-1";
    let renewals = f.calls.with(|m| m.renewals);
    let found = f.control("GET", route, "").await["body"].clone();
    assert_eq!(found["status"], "confirmed");
    assert_eq!(found["call_state"], "dialing");
    assert_eq!(
        f.calls.with(|m| m.renewals),
        renewals,
        "a lookup keeps no call alive"
    );
    let status = f.control("GET", "/api/calls/status", "").await["body"].clone();
    assert!(status["active"].get("connected_at").is_none());
    f.calls.set("call-1", 4);
    let status = f.control("GET", "/api/calls/status", "").await["body"].clone();
    let connected = status["active"]["connected_at"].clone();
    assert!(connected.is_string());
    f.calls.set("call-1", 7);
    let status = f.control("GET", "/api/calls/status", "").await["body"].clone();
    assert_eq!(status["history"][0]["connected_at"], connected);
    assert_eq!(
        f.control("GET", route, "").await["body"]["call_state"],
        "ended"
    );
}

#[test]
fn signal_bars_need_a_live_reading_of_the_same_line() {
    let line = rustsimhub_domain::LineEpoch(7);
    let (stats, _guard) = crate::observer::test_radio_stats(line);
    let metrics = Arc::new(Mutex::new(stats));
    // The fixture reads 81 percent and no RSRP.
    assert_eq!(line_signal(Some(&metrics), 7).unwrap().level, 4);
    assert_eq!(line_signal(Some(&metrics), 8), None);
    assert_eq!(line_signal(None, 7), None);
}

impl Fixture {
    async fn pcm_open_call(&mut self, call: &str) -> Result<Value, Error> {
        use base64::Engine;
        let nonce = fresh_nonce();
        let at = now_ms().div_euclid(1000);
        let agent = self
            .controller
            .inner
            .lock()
            .unwrap()
            .gateway
            .agent_id()
            .to_owned();
        let binding = format!("{agent}\n{call}\n{call}");
        let signature = sign(
            &self.secret,
            &canonical("PCM", "/v2/pcm/call", binding.as_bytes(), at, &nonce),
        );
        let encoded = base64::engine::general_purpose::STANDARD.encode(binding);
        self.ask(AuthCommand::AirsimPcmOpen {
            preface: format!("AIRSIMVWL2 {at} {nonce} {signature} {encoded}\n"),
            peer: PEER.into(),
        })
        .await
    }
    /// Relabels the occupied slot and returns its previous owner.
    fn pcm_slot_owner(&self, owner: &str) -> String {
        let mut inner = self.controller.inner.lock().unwrap();
        inner.pcm.as_mut().unwrap().set_pairing_for_test(owner)
    }
    fn pcm_line(&mut self) -> String {
        let nonce = fresh_nonce();
        let at = now_ms().div_euclid(1000);
        let signature = sign(&self.secret, &canonical("PCM", "/v1/pcm", b"", at, &nonce));
        format!("AIRSIMVWL1 {at} {nonce} {signature}\n")
    }
    async fn pcm_open(&mut self) -> Result<Value, Error> {
        let preface = self.pcm_line();
        self.ask(AuthCommand::AirsimPcmOpen {
            preface,
            peer: PEER.into(),
        })
        .await
    }
    async fn active_pcm_call(&mut self) {
        assert_eq!(self.pair().await["status"], 200);
        assert_eq!(
            self.control(
                "POST",
                "/api/calls/dial",
                r#"{"number":"10010","operation_id":"pcm-op"}"#
            )
            .await["status"],
            200
        );
        self.calls.set("call-1", 4);
    }
}

#[tokio::test]
async fn pcm_requires_a_signed_private_phone_and_its_own_active_call() {
    let mut f = fixture();
    assert_eq!(f.pair().await["status"], 200);
    assert!(f.pcm_open().await.is_err(), "no owned call");
    assert_eq!(
        f.control(
            "POST",
            "/api/calls/dial",
            r#"{"number":"10010","operation_id":"pcm-op"}"#
        )
        .await["status"],
        200
    );
    let waiting = f.pcm_open().await.unwrap();
    assert!(
        waiting["credentials"].is_null(),
        "dialling must not issue a media grant"
    );
    let ticket = waiting["ticket"].as_str().unwrap().to_owned();
    assert_eq!(
        f.ask(AuthCommand::AirsimPcmPulse {
            ticket: ticket.clone(),
            close: false
        })
        .await
        .unwrap()["waiting"],
        true
    );
    assert!(!f.calls.log().iter().any(|s| s == "issue_media"));
    f.ask(AuthCommand::AirsimPcmPulse {
        ticket,
        close: true,
    })
    .await
    .unwrap();
    f.calls.set("call-1", 4);
    let preface = f.pcm_line();
    assert!(f
        .ask(AuthCommand::AirsimPcmOpen {
            preface: preface.clone(),
            peer: "8.8.8.8".into()
        })
        .await
        .is_err());
    let opened = f
        .ask(AuthCommand::AirsimPcmOpen {
            preface: preface.clone(),
            peer: PEER.into(),
        })
        .await
        .unwrap();
    assert_eq!(opened["pcm_rate"], 8_000);
    assert!(
        opened["credentials"].is_null(),
        "opening alone never issues the grant"
    );
    assert!(f.pcm_open().await.is_err(), "one slot, no replacement");
    let ticket = opened["ticket"].as_str().unwrap().to_owned();
    assert!(
        f.ask(AuthCommand::AirsimPcmPulse {
            ticket: "0".repeat(32),
            close: true
        })
        .await
        .is_err(),
        "another capability cannot stop it"
    );
    let activated = f
        .ask(AuthCommand::AirsimPcmPulse {
            ticket: ticket.clone(),
            close: false,
        })
        .await
        .unwrap();
    assert_eq!(activated["active"], true);
    assert_eq!(
        activated["credentials"]["ticket"].as_array().unwrap().len(),
        32
    );
    assert!(
        f.ask(AuthCommand::AirsimPcmPulse {
            ticket: ticket.clone(),
            close: false
        })
        .await
        .unwrap()["credentials"]
            .is_null(),
        "grant is never re-issued on pulse/retry"
    );
    assert_eq!(
        f.ask(AuthCommand::AirsimPcmPulse {
            ticket: ticket.clone(),
            close: true
        })
        .await
        .unwrap()["active"],
        false
    );
    assert!(
        f.ask(AuthCommand::AirsimPcmOpen {
            preface,
            peer: PEER.into()
        })
        .await
        .is_err(),
        "consumed handshake cannot replay"
    );
    assert!(
        f.pcm_open().await.is_ok(),
        "a fresh signed handshake may reconnect explicitly"
    );
}

#[tokio::test]
async fn pcm_pulse_stops_on_call_loss_disable_pair_revocation_or_principal_revocation() {
    for mode in 0..4 {
        let mut f = fixture();
        f.active_pcm_call().await;
        let opened = f.pcm_open().await.unwrap();
        let ticket = opened["ticket"].as_str().unwrap().to_owned();
        match mode {
            0 => f.calls.set("call-1", 7),
            1 => {
                f.configure(false, 8_000).await.unwrap();
            }
            2 => {
                let id = f.controller.inner.lock().unwrap().gateway.pairings()[0]
                    .id
                    .clone();
                f.ask(AuthCommand::AirsimRevoke {
                    token: f.owner.clone(),
                    pairing_id: id,
                })
                .await
                .unwrap();
            }
            _ => {
                let key = Auth::gateway_public_key(
                    f.controller.inner.lock().unwrap().seed.as_ref().unwrap(),
                );
                f.auth.lock().unwrap().revoke(&f.owner, key).unwrap();
            }
        }
        assert!(
            f.ask(AuthCommand::AirsimPcmPulse {
                ticket,
                close: false
            })
            .await
            .is_err(),
            "mode {mode}"
        );
    }
}

#[tokio::test]
async fn pcm_rate_changes_and_expired_liveness_cannot_extend_an_old_audio_link() {
    let mut f = fixture();
    f.active_pcm_call().await;
    f.configure(true, 16_000).await.unwrap();
    let opened = f.pcm_open().await.unwrap();
    assert_eq!(opened["pcm_rate"], 16_000);
    let ticket = opened["ticket"].as_str().unwrap().to_owned();
    f.configure(true, 8_000).await.unwrap();
    assert!(f
        .ask(AuthCommand::AirsimPcmPulse {
            ticket,
            close: false
        })
        .await
        .is_err());
    let opened = f.pcm_open().await.unwrap();
    f.controller
        .inner
        .lock()
        .unwrap()
        .pcm
        .as_mut()
        .unwrap()
        .expire_for_test();
    assert!(f
        .ask(AuthCommand::AirsimPcmPulse {
            ticket: opened["ticket"].as_str().unwrap().into(),
            close: false
        })
        .await
        .is_err());
}

#[tokio::test]
async fn pcm_respects_the_calling_phone_identity_and_its_mute_setting() {
    let mut f = fixture();
    f.active_pcm_call().await;
    let real_owner = f
        .controller
        .inner
        .lock()
        .unwrap()
        .call_book
        .lease
        .as_ref()
        .unwrap()
        .0
        .clone();
    f.controller
        .inner
        .lock()
        .unwrap()
        .call_book
        .lease
        .as_mut()
        .unwrap()
        .0 = "another-paired-phone".into();
    assert!(
        f.pcm_open().await.is_err(),
        "a paired phone cannot use another phone's call"
    );
    f.controller
        .inner
        .lock()
        .unwrap()
        .call_book
        .lease
        .as_mut()
        .unwrap()
        .0 = real_owner;
    let opened = f.pcm_open().await.unwrap();
    assert_eq!(
        f.control("POST", "/api/calls/audio/mute", r#"{"muted":true}"#)
            .await["status"],
        200
    );
    assert_eq!(
        f.ask(AuthCommand::AirsimPcmPulse {
            ticket: opened["ticket"].as_str().unwrap().into(),
            close: false
        })
        .await
        .unwrap()["muted"],
        true
    );
}

/// A scripted modem behind the call controller's interface. It enforces the
/// same lease rules Core does, so the gateway cannot pass by skipping them.
#[derive(Default)]
struct FakeCalls {
    state: Mutex<Modem>,
}
#[derive(Default)]
struct Modem {
    live: Vec<(String, i64, i64)>, // id, direction, modem_state
    owned: Option<(String, u64)>,  // call id, lease generation
    operations: Vec<(
        String,
        rustsimhub_domain::CallAction,
        Option<String>,
        String,
    )>,
    log: Vec<String>,
    renewals: u32,
    status_reads: usize,
    submit_state: Option<&'static str>,
    fail: Option<&'static str>,
    refuse_renew: bool,
    unavailable: bool,
    media_busy: bool,
    next: u32,
}
impl FakeCalls {
    fn with<T>(&self, f: impl FnOnce(&mut Modem) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }
    fn ring(&self, id: &str) {
        self.with(|m| m.live.push((id.into(), 1, 3)));
    }
    fn set(&self, id: &str, modem_state: i64) {
        self.with(|m| {
            if modem_state == 7 {
                m.live.retain(|c| c.0 != id);
                if m.owned.as_ref().is_some_and(|o| o.0 == id) {
                    m.owned = None;
                }
            } else if let Some(call) = m.live.iter_mut().find(|c| c.0 == id) {
                call.2 = modem_state;
            }
        });
    }
    fn log(&self) -> Vec<String> {
        self.with(|m| std::mem::take(&mut m.log))
    }
}
fn fake_lease(call_id: &str, generation: u64) -> Value {
    json!({"call_id": call_id, "boot": "synthetic-boot", "line": 1, "generation": generation, "expires_in_seconds": 30})
}
impl CallPort for FakeCalls {
    fn request(
        &self,
        _: &tokio::runtime::Handle,
        command: AuthCommand,
    ) -> Result<Value, &'static str> {
        use rustsimhub_domain::CallAction as A;
        self.with(|m| match command {
            AuthCommand::CallStatus { .. } => { m.status_reads += 1; Ok(json!({
                "available": !m.unavailable,
                "live_calls": m.live.iter().map(|(id, direction, state)| json!({
                    "id": id, "line": 1, "direction": direction, "modem_state": state,
                    "availability": "observed", "state": "synthetic",
                })).collect::<Vec<_>>(),
            })) },
            AuthCommand::PrepareCall { idempotency_key, action, call_id, payload, .. } => {
                if let Some(code) = m.fail {
                    return Err(code);
                }
                if !m.operations.iter().any(|o| o.0 == idempotency_key) {
                    m.operations.push((idempotency_key.clone(), action, call_id.clone(), payload));
                }
                Ok(json!({"operation": {"id": idempotency_key, "state": "prepared", "call_id": call_id}, "lease": null}))
            }
            AuthCommand::SubmitCall { operation_id, lease, urgent, .. } => {
                let (_, action, call_id, payload) = m
                    .operations
                    .iter()
                    .find(|o| o.0 == operation_id)
                    .cloned()
                    .ok_or("unknown_operation")?;
                let held = lease.as_ref().map(|l| (l.call_id.clone(), l.generation));
                m.log.push(format!("{} {} lease={} urgent={urgent}", action.name(), call_id.as_deref().unwrap_or(&payload), held.is_some()));
                if let Some(state) = m.submit_state {
                    return Ok(json!({"operation": {"id": operation_id, "state": state, "call_id": call_id}, "lease": null}));
                }
                let id = match action {
                    A::Dial => {
                        if m.owned.is_some() { return Err("call_owned"); }
                        if !m.live.is_empty() { return Err("modem_busy"); }
                        m.next += 1;
                        let id = format!("call-{}", m.next);
                        m.live.push((id.clone(), 2, 1));
                        m.owned = Some((id.clone(), u64::from(m.next)));
                        id
                    }
                    A::Accept => {
                        let id = call_id.ok_or("invalid")?;
                        if m.owned.is_some() { return Err("call_owned"); }
                        let call = m.live.iter_mut().find(|c| c.0 == id && c.2 == 3).ok_or("call_unavailable")?;
                        call.2 = 4;
                        m.next += 1;
                        m.owned = Some((id.clone(), u64::from(m.next)));
                        id
                    }
                    A::Hangup => {
                        let id = call_id.ok_or("invalid")?;
                        let ringing = m.live.iter().any(|c| c.0 == id && c.1 == 1 && c.2 == 3);
                        // Core's rule: the holder's lease, or an unowned ringing incoming call.
                        if held != m.owned.clone().filter(|o| o.0 == id) || (held.is_none() && !ringing) {
                            return Err("lease_required");
                        }
                        m.live.retain(|c| c.0 != id);
                        m.owned = None;
                        id
                    }
                    A::Dtmf => {
                        let id = call_id.ok_or("invalid")?;
                        if held.is_none() || held != m.owned { return Err("lease_required"); }
                        id
                    }
                };
                let lease = m.owned.as_ref().filter(|o| o.0 == id).map(|o| fake_lease(&o.0, o.1));
                Ok(json!({"operation": {"id": operation_id, "state": "submitted", "call_id": id}, "lease": lease}))
            }
            AuthCommand::RenewCall { lease, .. } => {
                if m.refuse_renew || m.owned != Some((lease.call_id.clone(), lease.generation)) {
                    return Err("lease_expired");
                }
                m.renewals += 1;
                Ok(json!({"lease": fake_lease(&lease.call_id, lease.generation)}))
            }
            AuthCommand::IssueMedia { lease, peer_key, .. } => {
                if m.media_busy { return Err("media_denied"); }
                if m.owned != Some((lease.call_id.clone(), lease.generation))
                    || !m.live.iter().any(|c|c.0==lease.call_id && c.2==4) || m.unavailable {
                    return Err("media_denied");
                }
                m.log.push("issue_media".into());
                Ok(json!({"ticket":vec![7u8;32],"peer_key":peer_key,"boot":"synthetic-boot"}))
            }
            AuthCommand::CheckMediaLease { lease, .. } => {
                if m.owned != Some((lease.call_id.clone(), lease.generation))
                    || !m.live.iter().any(|c|c.0==lease.call_id && c.2==4) || m.unavailable {
                    return Err("media_denied");
                }
                Ok(json!({"media_lease_valid":true}))
            }
            _ => Err("invalid_call_command"),
        })
    }
}

struct Fixture {
    _dirs: (tempfile::TempDir, tempfile::TempDir, tempfile::TempDir),
    store: Store,
    auth: Arc<Mutex<Auth>>,
    owner: String,
    state: PathBuf,
    controller: Controller,
    calls: Arc<FakeCalls>,
    secret: [u8; 32],
    client_id: Option<&'static str>,
}
fn directory() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::set_permissions(d.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    d
}
fn login(auth: &mut Auth, key: &SigningKey) -> String {
    let c = auth
        .login_challenge(key.verifying_key().to_bytes())
        .unwrap();
    auth.login_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned()
}
fn fixture() -> Fixture {
    let (data, identity, state) = (directory(), directory(), directory());
    let store = Store::open(data.path()).unwrap();
    let mut auth = Auth::new(Identity::open(identity.path()).unwrap(), store.handle()).unwrap();
    let key = SigningKey::from_bytes(&[113; 32]);
    let c = auth
        .bootstrap_challenge(key.verifying_key().to_bytes())
        .unwrap();
    auth.bootstrap_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap();
    let owner = login(&mut auth, &key);
    store
        .handle()
        .observe_line(LineObservation {
            backend: "synthetic".into(),
            fingerprint: Some([1; 32]),
            status: LineStatus::Ready,
        })
        .unwrap();
    let path = state.path().to_owned();
    let calls = Arc::new(FakeCalls::default());
    Fixture {
        controller: Controller::open(&path, None, Some(calls.clone() as Arc<dyn CallPort>))
            .unwrap(),
        calls,
        state: path,
        _dirs: (data, identity, state),
        store,
        auth: Arc::new(Mutex::new(auth)),
        owner,
        secret: [0x42; 32],
        client_id: None,
    }
}
impl Fixture {
    async fn ask(&self, command: AuthCommand) -> Result<Value, Error> {
        self.controller.request(self.auth.clone(), command).await
    }
    async fn configure(&self, enabled: bool, pcm_rate: u32) -> Result<Value, Error> {
        self.ask(AuthCommand::AirsimConfigure {
            token: self.owner.clone(),
            enabled,
            pcm_rate,
        })
        .await
    }
    fn receive(&self, n: u32, text: &str) -> String {
        let h = self.store.handle();
        h.receive_sms(IncomingSms {
            line: h.line_epoch().unwrap(),
            source: format!("synthetic-source-{n}"),
            sender: "synthetic-sender".into(),
            timestamp: "2026-11-02T14:13:20+08:00".into(),
            text: text.into(),
            data: vec![],
        })
        .unwrap()
        .id
    }
    /// Enables the gateway and pairs one synthetic phone, as the app would.
    async fn pair(&mut self) -> Value {
        self.configure(true, 8_000).await.unwrap();
        let opened = self
            .ask(AuthCommand::AirsimOpenPairing {
                token: self.owner.clone(),
            })
            .await
            .unwrap();
        let code = opened["code"].as_str().unwrap().to_owned();
        assert_eq!(
            opened["expires_in_seconds"],
            rustsimhub_airsim::PAIRING_LIFETIME_SECONDS
        );
        let info = self.pairing("GET", "/pair/v1/info", "").await;
        assert_eq!(info["status"], 200, "{info}");
        let session = info["body"]["session_id"].as_str().unwrap().to_owned();
        let server = decode_base64url(info["body"]["server_public_key"].as_str().unwrap()).unwrap();
        let client = StaticSecret::from([5u8; 32]);
        let registration = json!({"vowlan_secret": base64url(&self.secret), "device_id": "synthetic-AB12",
                "pairing_client_id": self.client_id});
        let sealed = seal_registration(
            &client,
            &server,
            registration.to_string().as_bytes(),
            &session,
            &code,
            [3; 12],
        )
        .unwrap();
        let claim = json!({"version": 1, "session_id": session,
            "client_public_key": base64url(PublicKey::from(&client).as_bytes()),
            "sealed_registration": base64url(&sealed)});
        self.pairing("POST", "/pair/v1/claim", &claim.to_string())
            .await
    }
    async fn pairing(&self, method: &str, target: &str, body: &str) -> Value {
        self.ask(AuthCommand::AirsimPairing {
            method: method.into(),
            target: target.into(),
            body: body.into(),
            peer: PEER.into(),
        })
        .await
        .unwrap()
    }
    /// A request signed the way the app's VoWLANAuth does.
    async fn control(&mut self, method: &str, target: &str, body: &str) -> Value {
        let nonce = fresh_nonce();
        let at = now_ms().div_euclid(1000);
        let signature = sign(
            &self.secret,
            &canonical(method, target, body.as_bytes(), at, &nonce),
        );
        self.ask(AuthCommand::AirsimControl {
            method: method.into(),
            target: target.into(),
            version: Some("1".into()),
            timestamp: Some(at.to_string()),
            nonce: Some(nonce),
            signature: Some(signature),
            body: body.into(),
            peer: PEER.into(),
        })
        .await
        .unwrap()
    }
    fn clients(&self) -> usize {
        self.auth
            .lock()
            .unwrap()
            .clients(&self.owner)
            .unwrap()
            .iter()
            .filter(|p| p.kind == Kind::Client && p.active)
            .count()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn management_needs_the_owner_and_the_gateway_starts_disabled() {
    let f = fixture();
    let status = f
        .ask(AuthCommand::AirsimStatus {
            token: f.owner.clone(),
        })
        .await
        .unwrap();
    assert_eq!(status["enabled"], false);
    assert_eq!(status["pcm_rate"], 8000);
    assert_eq!(status["pairings"], json!([]));
    assert_eq!(status["calls_supported"], true);
    assert_eq!(status["audio_supported"], true);
    assert_eq!(f.clients(), 0);
    assert!(
        !f.state.join("airsim.json").exists(),
        "reading status writes nothing"
    );

    let stranger = "0".repeat(64);
    for command in [
        AuthCommand::AirsimStatus {
            token: stranger.clone(),
        },
        AuthCommand::AirsimConfigure {
            token: stranger.clone(),
            enabled: true,
            pcm_rate: 8_000,
        },
        AuthCommand::AirsimOpenPairing {
            token: stranger.clone(),
        },
        AuthCommand::AirsimClosePairing {
            token: stranger.clone(),
        },
        AuthCommand::AirsimRevoke {
            token: stranger.clone(),
            pairing_id: "0".repeat(24),
        },
    ] {
        assert!(matches!(f.ask(command).await, Err(Error::Forbidden)));
    }
    assert!(
        matches!(
            f.ask(AuthCommand::AirsimOpenPairing {
                token: f.owner.clone()
            })
            .await,
            Err(Error::Forbidden)
        ),
        "no pairing window while disabled"
    );
    assert_eq!(f.pairing("GET", "/pair/v1/info", "").await["status"], 410);
    assert!(matches!(
        f.configure(true, 44_100).await,
        Err(Error::InvalidInput)
    ));
    assert_eq!(f.clients(), 0, "a refused setting creates no principal");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_paired_phone_reads_status_and_only_messages_received_after_pairing() {
    let mut f = fixture();
    f.receive(1, "before pairing");
    let claimed = f.pair().await;
    assert_eq!(claimed["status"], 200, "{claimed}");
    assert_eq!(claimed["body"]["control_port"], 7592);
    assert_eq!(
        f.clients(),
        1,
        "the gateway is one ordinary client the owner can see"
    );

    let file = f.state.join("airsim.json");
    assert_eq!(
        std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let stored = std::fs::read_to_string(&file).unwrap();
    assert!(stored.contains("\"enabled\":true"));

    let health = f.control("GET", "/v1/health", "").await;
    assert_eq!(health["status"], 200, "{health}");
    assert_eq!(health["body"]["agent_kind"], "rustsimhub");
    assert_eq!(
        f.control("GET", "/api/health", "").await["body"]["cellular_state"],
        "registered"
    );
    assert_eq!(
        f.control("GET", "/api/sms", "").await["body"],
        json!([]),
        "older messages stay private"
    );

    let id = f.receive(2, "您的验证码是 482916");
    let list = f.control("GET", "/api/sms", "").await;
    assert_eq!(list["body"].as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list["body"][0]["delivery_id"], id);
    assert_eq!(list["body"][0]["content"], "您的验证码是 482916");
    assert_eq!(list["body"][0]["code"], "482916");
    assert_eq!(list["body"][0]["timestamp"], "2026-11-02T06:13:20.000Z");
    let ack = json!({"ids": [id]}).to_string();
    assert_eq!(
        f.control("POST", "/api/sms/ack", &ack).await["body"]["acknowledged"],
        1
    );
    assert_eq!(f.control("GET", "/api/sms", "").await["body"], json!([]));

    assert_eq!(
        f.control("GET", "/api/calls/status", "").await["body"]["active"],
        Value::Null
    );
    let send = f
        .control(
            "POST",
            "/api/sms/send",
            r#"{"phone":"10010","message":"x"}"#,
        )
        .await;
    assert_eq!(
        send["status"], 503,
        "no sender in this fixture: nothing is claimed as sent"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disabling_revoking_and_owner_revocation_cut_the_phone_off() {
    let mut f = fixture();
    assert_eq!(f.pair().await["status"], 200);
    assert_eq!(f.control("GET", "/api/health", "").await["status"], 200);

    f.configure(false, 8_000).await.unwrap();
    assert_eq!(
        f.clients(),
        0,
        "disabling withdraws the gateway's authority"
    );
    assert_eq!(f.control("GET", "/api/health", "").await["status"], 503);
    assert_eq!(f.pairing("GET", "/pair/v1/info", "").await["status"], 410);

    let status = f.configure(true, 16_000).await.unwrap();
    assert_eq!(status["pcm_rate"], 16000);
    assert_eq!(
        status["pairings"].as_array().unwrap().len(),
        1,
        "the pairing survived the pause"
    );
    assert_eq!(f.clients(), 1);
    assert_eq!(f.control("GET", "/api/health", "").await["status"], 200);

    // The owner removes the gateway from the ordinary client list.
    let seed: Value =
        serde_json::from_str(&std::fs::read_to_string(f.state.join("airsim.json")).unwrap())
            .unwrap();
    let seed = <[u8; 32]>::try_from(&decode_base64url(seed["seed"].as_str().unwrap()).unwrap()[..])
        .unwrap();
    f.auth
        .lock()
        .unwrap()
        .revoke(&f.owner, Auth::gateway_public_key(&seed))
        .unwrap();
    assert_eq!(f.control("GET", "/api/health", "").await["status"], 401);
    let status = f
        .ask(AuthCommand::AirsimStatus {
            token: f.owner.clone(),
        })
        .await
        .unwrap();
    assert_eq!(
        status["pairings"],
        json!([]),
        "a phone whose authority is gone is unpaired"
    );

    let mut f = fixture();
    assert_eq!(f.pair().await["status"], 200);
    let status = f
        .ask(AuthCommand::AirsimStatus {
            token: f.owner.clone(),
        })
        .await
        .unwrap();
    let id = status["pairings"][0]["id"].as_str().unwrap().to_owned();
    assert!(!status.to_string().contains("secret"));
    let revoked = f
        .ask(AuthCommand::AirsimRevoke {
            token: f.owner.clone(),
            pairing_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(revoked["revoked"], true);
    assert_eq!(f.control("GET", "/api/health", "").await["status"], 401);
    let again = f
        .ask(AuthCommand::AirsimRevoke {
            token: f.owner.clone(),
            pairing_id: id,
        })
        .await
        .unwrap();
    assert_eq!(again["revoked"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nas_binding_is_independent_of_airsim_and_needs_an_owner_to_unlink() {
    let mut f = fixture();
    assert_eq!(f.pair().await["status"], 200);
    let airsim_key = f.secret;
    let airsim = f.controller.clone();
    f.controller = Controller::open_nas(&f.state, None, None).unwrap();
    f.secret = [0x17; 32];
    assert_eq!(f.pair().await["status"], 200);
    assert!(f.state.join(NAS_FILE).is_file());
    f.controller = Controller::open_nas(&f.state, None, None).unwrap();
    assert_eq!(f.control("GET", "/v1/health", "").await["status"], 200);
    assert!(matches!(
        f.ask(AuthCommand::AirsimOpenPairing {
            token: f.owner.clone()
        })
        .await,
        Err(Error::Forbidden)
    ));
    let status = f
        .ask(AuthCommand::AirsimStatus {
            token: f.owner.clone(),
        })
        .await
        .unwrap();
    let id = status["pairings"][0]["id"].as_str().unwrap().to_owned();
    assert!(f
        .ask(AuthCommand::AirsimRevoke {
            token: "0".repeat(64),
            pairing_id: id.clone()
        })
        .await
        .is_err());
    assert_eq!(f.control("GET", "/v1/health", "").await["status"], 200);
    assert_eq!(
        f.ask(AuthCommand::AirsimRevoke {
            token: f.owner.clone(),
            pairing_id: id
        })
        .await
        .unwrap()["revoked"],
        true
    );
    assert_eq!(f.control("GET", "/v1/health", "").await["status"], 401);
    f.controller = airsim;
    f.secret = airsim_key;
    assert_eq!(f.control("GET", "/v1/health", "").await["status"], 200);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pairings_survive_a_restart_and_damaged_state_is_left_alone() {
    let mut f = fixture();
    assert_eq!(f.pair().await["status"], 200);
    f.controller = Controller::open(&f.state, None, None).unwrap();
    assert_eq!(
        f.control("GET", "/v1/health", "").await["status"],
        200,
        "restart keeps the pairing"
    );
    let id = f.receive(7, "after restart");
    assert_eq!(
        f.control("GET", "/api/sms", "").await["body"][0]["delivery_id"],
        id
    );

    let file = f.state.join("airsim.json");
    for damage in ["not json", "{}", r#"{"format":2}"#] {
        std::fs::write(&file, damage).unwrap();
        assert!(
            matches!(Controller::open(&f.state, None, None), Err(Error::Storage)),
            "{damage}"
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            damage,
            "never overwritten"
        );
    }
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink("/dev/null", &file).unwrap();
    assert!(
        matches!(Controller::open(&f.state, None, None), Err(Error::Storage)),
        "a link is not followed"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_held_poll_is_continued_by_ticket_until_something_changes() {
    let mut f = fixture();
    assert_eq!(f.pair().await["status"], 200);
    let first = f.control("GET", "/api/events", "").await;
    let revision = first["body"]["revision"].as_u64().unwrap();
    let held = f
        .control(
            "GET",
            &format!("/api/events?after={revision}&timeout_ms=30000"),
            "",
        )
        .await;
    assert_eq!(held["wait"], true, "{held}");
    let ticket = held["ticket"].as_str().unwrap().to_owned();
    let poll = |ticket: String| AuthCommand::AirsimPoll { ticket };
    assert_eq!(f.ask(poll(ticket.clone())).await.unwrap()["wait"], true);

    f.receive(3, "new message");
    let changed = f.ask(poll(ticket.clone())).await.unwrap();
    assert_eq!(changed["status"], 200, "{changed}");
    assert_eq!(changed["body"]["sms_pending"], 1);
    assert_ne!(changed["body"]["revision"].as_u64().unwrap(), revision);
    assert_eq!(
        f.ask(poll(ticket)).await.unwrap()["status"],
        410,
        "a ticket answers once"
    );
    assert_eq!(f.ask(poll("0".repeat(32))).await.unwrap()["status"], 410);

    let now = f
        .control("GET", "/api/events?after=1&timeout_ms=0", "")
        .await;
    assert_eq!(now["status"], 200);
}

#[test]
fn modem_timestamps_are_parsed_strictly_or_reported_unknown() {
    assert_eq!(sms_time_ms("2026-11-02T06:13:20Z"), Some(1_793_600_000_000));
    assert_eq!(sms_time_ms("2026-11-02T06:13:20"), Some(1_793_600_000_000));
    assert_eq!(
        sms_time_ms("2026-11-02T14:13:20+08:00"),
        Some(1_793_600_000_000)
    );
    assert_eq!(
        sms_time_ms("2026-11-01T22:13:20-08:00"),
        Some(1_793_600_000_000)
    );
    assert_eq!(sms_time_ms("2000-02-29T00:00:00Z"), Some(951_782_400_000));
    for bad in [
        "",
        "synthetic",
        "2026-13-02T06:13:20Z",
        "2026-11-02 06:13:20",
        "2026-11-02T25:13:20Z",
        "2026-11-02T06:13:20+0800",
        "2026-11-02T06:13:20+08:0x",
        "2026-11-0２T06:13:20Z",
    ] {
        assert_eq!(sms_time_ms(bad), None, "{bad:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_outgoing_call_is_dialled_followed_and_hung_up_with_the_gateways_lease() {
    let mut f = fixture();
    assert_eq!(f.pair().await["status"], 200);
    let dialled = f
        .control(
            "POST",
            "/api/calls/dial",
            r#"{"number":"100 10","operation_id":"op-1"}"#,
        )
        .await;
    assert_eq!(dialled["status"], 200, "{dialled}");
    assert_eq!(dialled["body"]["call_id"], "call-1");
    assert!(dialled["body"]["operation_proof"].is_string());
    assert_eq!(f.calls.log(), ["dial 10010 lease=false urgent=false"]);

    // The app repeats the same operation: Core's idempotency key is the same, nothing is dialled twice.
    let again = f
        .control(
            "POST",
            "/api/calls/dial",
            r#"{"number":"100 10","operation_id":"op-1"}"#,
        )
        .await;
    assert_eq!(f.calls.with(|m| m.operations.len()), 1, "{again}");

    let status = f.control("GET", "/api/calls/status", "").await;
    assert_eq!(status["body"]["active"]["state"], "dialing", "{status}");
    assert_eq!(status["body"]["active"]["number"], "10010");
    assert_eq!(status["body"]["active"]["direction"], "outgoing");
    f.calls.set("call-1", 2);
    assert_eq!(
        f.control("GET", "/api/calls/status", "").await["body"]["active"]["state"],
        "alerting"
    );
    f.calls.set("call-1", 4);
    assert_eq!(
        f.control("GET", "/api/calls/status", "").await["body"]["active"]["state"],
        "active"
    );
    assert!(
        f.calls.with(|m| m.renewals) >= 2,
        "a present phone keeps its call"
    );

    f.calls.log();
    assert_eq!(
        f.control("POST", "/api/calls/dtmf", r##"{"digit":"#"}"##)
            .await["status"],
        200
    );
    assert_eq!(
        f.control("POST", "/api/calls/hangup", "").await["status"],
        200
    );
    assert_eq!(
        f.calls.log(),
        [
            "dtmf call-1 lease=true urgent=false",
            "hangup call-1 lease=true urgent=true"
        ]
    );
    let ended = f.control("GET", "/api/calls/status", "").await;
    assert_eq!(ended["body"]["active"], Value::Null);
    assert_eq!(ended["body"]["history"][0]["id"], "call-1");
    assert_eq!(ended["body"]["history"][0]["state"], "ended");
    assert_eq!(ended["body"]["history"][0]["missed"], false);
    assert!(ended["body"]["history"][0]["ended_at"].is_string());
    assert_eq!(
        f.control("POST", "/api/calls/hangup", "").await["status"],
        200,
        "hanging up nothing is idempotent"
    );
    assert!(f.calls.log().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn incoming_calls_ring_and_can_be_answered_rejected_or_missed() {
    let mut f = fixture();
    assert_eq!(f.pair().await["status"], 200);
    let first = f.control("GET", "/api/events", "").await;
    let revision = first["body"]["revision"].as_u64().unwrap();

    f.calls.ring("in-1");
    let ringing = f
        .control(
            "GET",
            &format!("/api/events?after={revision}&timeout_ms=0"),
            "",
        )
        .await;
    assert_eq!(
        ringing["body"]["call"]["active"]["state"], "incoming",
        "{ringing}"
    );
    assert_eq!(ringing["body"]["call"]["active"]["direction"], "incoming");
    assert_ne!(ringing["body"]["revision"].as_u64().unwrap(), revision);

    assert_eq!(
        f.control("POST", "/api/calls/answer", r#"{"call_id":"in-1"}"#)
            .await["status"],
        200
    );
    assert_eq!(f.calls.log(), ["accept in-1 lease=false urgent=false"]);
    assert_eq!(
        f.control("GET", "/api/calls/status", "").await["body"]["active"]["state"],
        "active"
    );
    f.calls.set("in-1", 7);
    let after = f.control("GET", "/api/calls/status", "").await;
    assert_eq!(
        after["body"]["history"][0]["missed"], false,
        "an answered call is not missed"
    );

    f.calls.ring("in-2");
    f.control("GET", "/api/calls/status", "").await;
    assert_eq!(
        f.control("POST", "/api/calls/reject", "").await["body"]["rejected"],
        true
    );
    assert_eq!(
        f.calls.log(),
        ["hangup in-2 lease=false urgent=true"],
        "an unowned ringing call is refused without a lease"
    );

    f.calls.ring("in-3");
    f.control("GET", "/api/calls/status", "").await;
    f.calls.set("in-3", 7);
    let history = f.control("GET", "/api/calls/status", "").await["body"]["history"].clone();
    assert_eq!(history[0]["id"], "in-3");
    assert_eq!(
        history[0]["missed"], true,
        "rang and ended without an answer"
    );
    assert_eq!(history.as_array().unwrap().len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn calls_the_gateway_does_not_control_and_uncertain_results_are_refused_honestly() {
    let mut f = fixture();
    assert_eq!(f.pair().await["status"], 200);

    // A call another client (the web page) dialled: visible, but not ours to end.
    f.calls.with(|m| {
        m.live.push(("web-1".into(), 2, 4));
        m.owned = Some(("web-1".into(), 99));
    });
    assert_eq!(
        f.control("GET", "/api/calls/status", "").await["body"]["active"]["id"],
        "web-1"
    );
    let hangup = f.control("POST", "/api/calls/hangup", "").await;
    assert_eq!(
        (hangup["status"].as_u64(), hangup["body"]["error"].as_str()),
        (Some(409), Some("这通电话不由本机控制"))
    );
    assert_eq!(
        f.control("POST", "/api/calls/dtmf", r#"{"digit":"1"}"#)
            .await["status"],
        409
    );
    assert!(f.calls.log().is_empty(), "nothing was sent to the modem");
    let busy = f
        .control("POST", "/api/calls/dial", r#"{"number":"10010"}"#)
        .await;
    assert_eq!(
        (busy["status"].as_u64(), busy["body"]["error"].as_str()),
        (Some(409), Some("线路正由其他设备控制"))
    );
    f.calls.set("web-1", 7);
    f.calls.log();

    for bad in [
        r#"{"number":"abc"}"#,
        r#"{"number":"12"}"#,
        r#"{"number":"+"}"#,
    ] {
        assert_eq!(
            f.control("POST", "/api/calls/dial", bad).await["status"],
            400,
            "{bad}"
        );
    }
    assert!(f.calls.log().is_empty());

    f.calls.with(|m| m.submit_state = Some("unknown"));
    let unknown = f
        .control("POST", "/api/calls/dial", r#"{"number":"10010"}"#)
        .await;
    assert_eq!(
        (
            unknown["status"].as_u64(),
            unknown["body"]["error"].as_str()
        ),
        (Some(502), Some("结果未确认，请勿重复操作"))
    );
    assert_eq!(
        f.calls.log().len(),
        1,
        "an uncertain dial is reported once and never retried"
    );
    f.calls.with(|m| m.submit_state = None);

    f.calls.with(|m| m.fail = Some("line_unavailable"));
    assert_eq!(
        f.control("POST", "/api/calls/dial", r#"{"number":"10010"}"#)
            .await["status"],
        503
    );
    f.calls.with(|m| m.fail = None);

    f.calls.with(|m| m.unavailable = true);
    assert_eq!(
        f.control("GET", "/api/calls/status", "").await["status"],
        503,
        "an unconfirmed catalogue is not an empty one"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_lease_ends_the_phones_control_and_another_phone_cannot_take_it() {
    let mut f = fixture();
    assert_eq!(f.pair().await["status"], 200);
    assert_eq!(
        f.control("POST", "/api/calls/dial", r#"{"number":"10010"}"#)
            .await["status"],
        200
    );

    // A second paired phone sees the call but may not hang it up.
    let first_secret = f.secret;
    f.secret = [0x55; 32];
    assert_eq!(f.pair().await["status"], 200);
    assert_eq!(
        f.control("GET", "/api/calls/status", "").await["body"]["active"]["id"],
        "call-1"
    );
    let other = f.control("POST", "/api/calls/hangup", "").await;
    assert_eq!(
        (other["status"].as_u64(), other["body"]["error"].as_str()),
        (Some(409), Some("通话由另一台手机控制"))
    );
    let renewals = f.calls.with(|m| m.renewals);
    f.control("GET", "/api/calls/status", "").await;
    assert_eq!(
        f.calls.with(|m| m.renewals),
        renewals,
        "only the controlling phone keeps the lease alive"
    );

    // Core stops honouring the lease (the phone was away too long).
    f.secret = first_secret;
    f.calls.with(|m| m.refuse_renew = true);
    f.control("GET", "/api/calls/status", "").await;
    f.calls.log();
    let lost = f.control("POST", "/api/calls/hangup", "").await;
    assert_eq!(
        (lost["status"].as_u64(), lost["body"]["error"].as_str()),
        (Some(409), Some("这通电话不由本机控制"))
    );
    assert!(
        f.calls.log().is_empty(),
        "no hangup is sent with a lease Core no longer honours"
    );
}

#[test]
fn dialled_numbers_are_normalised_or_refused() {
    assert_eq!(dial_number("100 10").as_deref(), Some("10010"));
    assert_eq!(
        dial_number("+86 (138) 0000-0000").as_deref(),
        Some("+8613800000000")
    );
    for bad in [
        "",
        "12",
        "+",
        "10010#",
        "1001０",
        "１００１０",
        "10+010",
        &"1".repeat(33),
    ] {
        assert_eq!(dial_number(bad), None, "{bad:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn voble_idle_observation_does_not_renew_the_previous_connection_call() {
    let mut f = fixture();
    assert_eq!(f.pair().await["status"], 200);
    assert_eq!(
        f.control("POST", "/api/calls/dial", r#"{"number":"10010"}"#)
            .await["status"],
        200
    );
    let before = f.calls.with(|m| m.renewals);
    for route in [
        "/api/calls/status?observe=1",
        "/api/calls/status?observe=1&own=other-call",
    ] {
        let observed = f.control("GET", route, "").await;
        assert_eq!(observed["body"]["active"]["id"], "call-1");
        assert_eq!(f.calls.with(|m| m.renewals), before);
    }
    let owned = f
        .control("GET", "/api/calls/status?observe=1&own=call-1", "")
        .await;
    assert_eq!(owned["status"], 200);
    assert_eq!(f.calls.with(|m| m.renewals), before + 1);
}

#[test]
fn nas_signal_requires_a_fresh_sample_for_the_registered_sim() {
    let (stats, guard) = crate::observer::test_radio_stats(rustsimhub_domain::LineEpoch(7));
    let metrics = Arc::new(Mutex::new(stats));
    let mut body = json!({"cellular_state": "registered", "line_epoch": 7});
    let nas_signal = |input: &Value, source: Option<&crate::observer::Metrics>| {
        let mut result = input.clone();
        nas_radio(&mut result, source);
        if result.get("signal_percent").is_some() {
            assert_eq!(result["access_technologies"], json!(["lte"]));
            assert_eq!(result["observer_storage_errors"], 0);
        } else {
            assert!(result.get("access_technologies").is_none());
        }
        for name in ["operator_code", "operator", "ims", "volte", "vowifi"] {
            assert!(result.get(name).is_none());
        }
        result["signal_percent"].as_u64()
    };
    assert_eq!(nas_signal(&body, None), None);
    assert_eq!(nas_signal(&body, Some(&metrics)), Some(81));
    body["line_epoch"] = json!(0);
    assert_eq!(nas_signal(&body, Some(&metrics)), None);
    body["line_epoch"] = json!(8);
    assert_eq!(nas_signal(&body, Some(&metrics)), None);
    body["line_epoch"] = json!(7);
    body["cellular_state"] = json!("searching");
    assert_eq!(nas_signal(&body, Some(&metrics)), None);
    body["cellular_state"] = json!("registered");
    drop(guard);
    assert_eq!(nas_signal(&body, Some(&metrics)), None);
}

#[test]
fn nas_sim_uses_observed_state_instead_of_redacted_identifiers() {
    for (state, name, inserted) in [
        (LineStatus::Ready, "ready", json!(true)),
        (LineStatus::Observing, "observing", json!(true)),
        (LineStatus::Locked, "locked", json!(true)),
        (LineStatus::Absent, "absent", json!(false)),
        (LineStatus::Unavailable, "unavailable", Value::Null),
    ] {
        let mut body = json!({"line_epoch":7,"iccid":"","imsi":"","sim_inserted":false});
        nas_sim(&mut body, Some((6, state)));
        assert!(body.get("sim_state").is_none());
        nas_sim(&mut body, Some((7, state)));
        assert_eq!(body["sim_state"], name);
        assert_eq!(body["sim_inserted"], inserted);
        assert_eq!(body["iccid"], "");
        assert_eq!(body["imsi"], "");
    }
}

impl Fixture {
    fn line(&self, backend: &str, card: u8) -> u64 {
        self.store
            .handle()
            .observe_line(LineObservation {
                backend: backend.into(),
                fingerprint: (card > 0).then_some([card; 32]),
                status: if card > 0 {
                    LineStatus::Ready
                } else {
                    LineStatus::Absent
                },
            })
            .unwrap()
            .line
            .0
    }
    fn dated(&self, source: u32, day: u32) -> String {
        let h = self.store.handle();
        h.receive_sms(IncomingSms {
            line: h.line_epoch().unwrap(),
            source: format!("modem-{source}"),
            sender: "synthetic-sender".into(),
            timestamp: format!("2026-11-{day:02}T14:13:20+08:00"),
            text: format!("message {day}"),
            data: vec![],
        })
        .unwrap()
        .id
    }
    async fn nas_list(&mut self) -> Vec<String> {
        let reply = self.control("GET", "/api/sms", "").await;
        assert_eq!(reply["status"], 200, "{reply}");
        let mut ids: Vec<String> = reply["body"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["delivery_id"].as_str().unwrap().to_owned())
            .collect();
        ids.reverse();
        ids
    }
    async fn nas_save(&mut self, ids: &[&String]) {
        let body = json!({ "ids": ids }).to_string();
        assert_eq!(
            self.control("POST", "/api/sms/ack", &body).await["status"],
            200
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nas_gets_each_message_once_across_reboots_card_swaps_and_time_offline() {
    let mut f = fixture();
    f.controller = Controller::open_nas(&f.state, None, None).unwrap();
    f.line("boot-1", 1);
    f.dated(1, 1);
    assert_eq!(f.pair().await["status"], 200);
    let saved = f.dated(2, 2);
    assert_eq!(f.nas_list().await, std::slice::from_ref(&saved));
    f.nas_save(&[&saved]).await;
    // Unplugged while the NAS is away. The modem lists its messages again, and
    // neither the saved one nor the one from before pairing is sent twice.
    let missed = f.dated(3, 3);
    f.line("boot-2", 1);
    f.controller = Controller::open_nas(&f.state, None, None).unwrap();
    for day in 1..=3 {
        f.dated(day, day);
    }
    let later = f.dated(4, 4);
    assert_eq!(f.nas_list().await, [missed.clone(), later.clone()]);
    // Another card, then none: its messages never mix with the first card's.
    f.line("boot-2:other", 2);
    let other = f.dated(1, 5);
    assert_eq!(f.nas_list().await, std::slice::from_ref(&other));
    f.nas_save(&[&other]).await;
    f.line("boot-2:none", 0);
    assert!(f.nas_list().await.is_empty());
    // The first card returns and the NAS still gets what it had not saved.
    f.line("boot-2", 1);
    for day in 1..=4 {
        f.dated(day, day);
    }
    assert_eq!(f.nas_list().await, [missed.clone(), later.clone()]);
    // Saving only the later one must not lose the earlier one.
    f.nas_save(&[&later]).await;
    f.controller = Controller::open_nas(&f.state, None, None).unwrap();
    assert_eq!(f.nas_list().await, std::slice::from_ref(&missed));
    f.nas_save(&[&missed, &later]).await;
    f.line("boot-3", 1);
    f.dated(4, 4);
    assert!(f.nas_list().await.is_empty());
    f.line("boot-3:other", 2);
    assert!(f.nas_list().await.is_empty());
    // Undated text cannot be proven to be a copy, so it is delivered.
    let h = f.store.handle();
    let undated = |source: &str| {
        h.receive_sms(IncomingSms {
            line: h.line_epoch().unwrap(),
            source: source.into(),
            sender: "synthetic-sender".into(),
            timestamp: String::new(),
            text: "undated".into(),
            data: vec![],
        })
        .unwrap()
        .id
    };
    let both = [undated("u1"), undated("u2")];
    assert_eq!(f.nas_list().await, both);
}

#[tokio::test]
async fn sip_owner_rekey_restart_and_first_answer_hold_the_only_lease() {
    let f = fixture();
    let open = || sip::Phones::open(&f.state, f.calls.clone()).unwrap();
    let s = open();
    let configure = |count| AuthCommand::SipConfigure {
        token: f.owner.clone(),
        count,
    };
    let req = |generation: &str, extension, action: &str, call: &str, value: &str| {
        AuthCommand::SipAgent {
            generation: generation.into(),
            extension,
            action: action.into(),
            call: call.into(),
            value: value.into(),
            registered: 7,
            address: "192.168.1.1".into(),
        }
    };
    assert!(s
        .run(
            &f.auth,
            AuthCommand::SipConfigure {
                token: "0".repeat(64),
                count: 3
            }
        )
        .is_err());
    let first = s.run(&f.auth, configure(3)).unwrap();
    assert_ne!(first["passwords"][0], first["passwords"][1]);
    let s = open();
    let cfg = s.run(&f.auth, req("", 0, "poll", "", "")).unwrap();
    assert_eq!(first["passwords"], cfg["passwords"]);
    let g = cfg["generation"].as_str().unwrap();
    let act = |ext, op| s.run(&f.auth, req(g, ext, op, "call-1", ""));
    f.calls.ring("call-1");
    assert!(act(201, "media").is_err());
    assert!(act(202, "answer").is_ok());
    assert!(act(201, "answer").is_err());
    assert!(act(203, "hangup").is_err());
    assert!(act(203, "media").is_err());
    assert!(act(202, "media").is_ok());
    assert!(s.run(&f.auth, configure(0)).is_err());
    assert!(act(202, "hangup").is_ok());
    assert!(s.run(&f.auth, req(g, 201, "dial", "", "12345")).is_ok());
    f.calls.set("call-2", 4);
    assert!(s.run(&f.auth, req(g, 202, "digit", "call-2", "1")).is_err());
    assert!(s.run(&f.auth, req(g, 201, "digit", "call-2", "1")).is_ok());
    assert!(s.run(&f.auth, req(g, 201, "hangup", "call-2", "")).is_ok());
    assert!(s
        .run(
            &f.auth,
            AuthCommand::SipStatus {
                token: f.owner.clone()
            }
        )
        .unwrap()
        .get("passwords")
        .is_none());
    assert_ne!(
        s.run(&f.auth, configure(1)).unwrap()["passwords"][0],
        first["passwords"][0]
    );
    assert!(act(201, "answer").is_err());
    s.run(&f.auth, configure(0)).unwrap();
    assert_eq!(
        open().run(&f.auth, req("", 0, "poll", "", "")).unwrap()["disabled"],
        true
    );
}

#[tokio::test]
async fn sip_room_policy_retains_credentials_and_fences_stale_edits_and_calls() {
    use rustsimhub_wire::SipLine;
    let f = fixture();
    let open = || sip::Phones::open(&f.state, f.calls.clone()).unwrap();
    let s = open();
    let configure = |count| AuthCommand::SipConfigure {
        token: f.owner.clone(),
        count,
    };
    let status = || AuthCommand::SipStatus {
        token: f.owner.clone(),
    };
    let agent = |generation: &str, extension, action: &str, call: &str, value: &str| {
        AuthCommand::SipAgent {
            generation: generation.into(),
            extension,
            action: action.into(),
            call: call.into(),
            value: value.into(),
            registered: 7,
            address: "192.0.2.1".into(),
        }
    };
    let original = s.run(&f.auth, configure(3)).unwrap();
    let old = s.run(&f.auth, status()).unwrap();
    let oldrev = old["policy"]["revision"].as_str().unwrap();
    let mut lines: Vec<SipLine> = serde_json::from_value(old["policy"]["lines"].clone()).unwrap();
    assert!(lines.iter().all(|p| p.ring && p.outbound));
    lines[0].label = "客厅".into();
    lines[0].outbound = false;
    lines[2].ring = false;
    let edit = |token: &str, revision: &str| AuthCommand::SipSetLines {
        token: token.into(),
        revision: revision.into(),
        lines: lines.clone(),
    };
    let private = s
        .run(&f.auth, agent("", 0, "poll", "", "lines-v1"))
        .unwrap();
    let g = private["generation"].as_str().unwrap();
    assert_ne!(oldrev, g);
    assert!(s.run(&f.auth, edit(&"0".repeat(64), oldrev)).is_err());
    f.calls.with(|m| m.unavailable = true);
    assert!(s.run(&f.auth, edit(&f.owner, oldrev)).is_err());
    f.calls.with(|m| m.unavailable = false);
    let blocked = f.state.join("sip.json.new");
    std::fs::create_dir(&blocked).unwrap();
    assert!(s.run(&f.auth, edit(&f.owner, oldrev)).is_err());
    assert_eq!(s.run(&f.auth, status()).unwrap()["policy"], old["policy"]);
    assert_eq!(
        open().run(&f.auth, status()).unwrap()["policy"],
        old["policy"]
    );
    std::fs::remove_dir(blocked).unwrap();
    let write = s.run(&f.auth, edit(&f.owner, oldrev)).unwrap();
    assert_eq!(write, json!({"outcome":"saved"}));
    assert_eq!(
        s.run(&f.auth, edit(&f.owner, oldrev)).unwrap()["outcome"],
        "stale"
    );
    let now = s.run(&f.auth, status()).unwrap();
    let rev = now["policy"]["revision"].as_str().unwrap();
    assert_ne!(rev, oldrev);
    assert_eq!(
        s.run(&f.auth, edit(&f.owner, rev)).unwrap()["outcome"],
        "unchanged"
    );
    assert!(!now.to_string().contains(g));
    assert!(!now.to_string().contains("passwords"));
    assert_eq!(now["policy"]["lines"][0]["label"], "客厅");
    let reopened = open();
    assert_eq!(
        reopened.run(&f.auth, status()).unwrap()["policy"],
        now["policy"]
    );
    assert!(reopened.run(&f.auth, agent("", 0, "poll", "", "")).is_err());
    let fresh = reopened
        .run(&f.auth, agent("", 0, "poll", "", "lines-v1"))
        .unwrap();
    assert_eq!(fresh["passwords"], original["passwords"]);
    assert_eq!(fresh["generation"], g);
    assert!(fresh.get("lines").is_none());
    let poll = reopened
        .run(&f.auth, agent(g, 0, "poll", "", "lines-v1"))
        .unwrap();
    assert_eq!(poll["ring"], 3);
    assert_eq!(poll["outbound"], 6);
    assert!(reopened
        .run(&f.auth, agent(g, 201, "dial", "", "12345"))
        .is_err());
    assert!(f.calls.with(|m| m.operations.is_empty()));
    f.calls.ring("call-1");
    let loosen = || AuthCommand::SipSetLines {
        token: f.owner.clone(),
        revision: rev.into(),
        lines: serde_json::from_value(old["policy"]["lines"].clone()).unwrap(),
    };
    assert!(reopened.run(&f.auth, loosen()).is_err());
    assert!(reopened
        .run(&f.auth, agent(g, 203, "answer", "call-1", ""))
        .is_err());
    assert!(f.calls.with(|m| m.operations.is_empty()));
    reopened
        .run(&f.auth, agent(g, 201, "answer", "call-1", ""))
        .unwrap();
    assert!(reopened.run(&f.auth, loosen()).is_err());
    reopened
        .run(&f.auth, agent(g, 201, "hangup", "call-1", ""))
        .unwrap();
    reopened.run(&f.auth, configure(2)).unwrap();
    let changed = reopened.run(&f.auth, status()).unwrap();
    assert_eq!(changed["policy"]["lines"][0]["outbound"], false);
    assert_eq!(changed["policy"]["lines"].as_array().unwrap().len(), 2);
    assert_ne!(changed["policy"]["revision"], rev);
}

#[tokio::test]
async fn sip_password_updates_cannot_restore_a_revoked_gateway() {
    use rustsimhub_wire::SipAccountChange::{ResetPassword, SetCount};
    let f = fixture();
    let s = sip::Phones::open(&f.state, f.calls.clone()).unwrap();
    let edit = |revision: &str, change| AuthCommand::SipEditAccounts {
        token: f.owner.clone(),
        revision: revision.into(),
        change,
    };
    let initialized = s.run(&f.auth, edit("", SetCount { count: 2 })).unwrap();
    let rev = initialized["revision"].as_str().unwrap();
    let config = f.state.join("sip.json");
    let original = std::fs::read(&config).unwrap();
    let state: Value = serde_json::from_slice(&original).unwrap();
    let seed: [u8; 32] = serde_json::from_value(state["seed"].clone()).unwrap();
    let key = Auth::gateway_public_key(&seed);
    f.auth.lock().unwrap().revoke(&f.owner, key).unwrap();
    assert!(s
        .run(&f.auth, edit(rev, ResetPassword { extension: 201 }))
        .is_err());
    assert!(s.run(&f.auth, edit(rev, SetCount { count: 3 })).is_err());
    assert!(s
        .run(
            &f.auth,
            AuthCommand::SipConfigure {
                token: f.owner.clone(),
                count: 1
            }
        )
        .is_err());
    assert!(f.auth.lock().unwrap().current_principal(key).is_err());
    assert!(std::fs::read(&config).unwrap() == original);
    let disabled = s.run(&f.auth, edit(rev, SetCount { count: 0 })).unwrap();
    assert_eq!(disabled["count"], 0);
    let reopened = sip::Phones::open(&f.state, f.calls.clone()).unwrap();
    let status = reopened
        .run(
            &f.auth,
            AuthCommand::SipStatus {
                token: f.owner.clone(),
            },
        )
        .unwrap();
    assert_eq!(status["count"], 0);
    assert!(reopened
        .run(&f.auth, edit("", SetCount { count: 1 }))
        .is_ok());
    assert!(f.auth.lock().unwrap().current_principal(key).is_err());
}

#[tokio::test]
async fn sip_edit_accounts_returns_only_new_credentials_and_fences_late_edits() {
    use rustsimhub_wire::SipAccountChange::{ResetAll, ResetPassword, SetCount};
    let f = fixture();
    let open = || sip::Phones::open(&f.state, f.calls.clone()).unwrap();
    let s = open();
    let edit = |revision: &str, change| AuthCommand::SipEditAccounts {
        token: f.owner.clone(),
        revision: revision.into(),
        change,
    };
    let status = || AuthCommand::SipStatus {
        token: f.owner.clone(),
    };
    let poll = || AuthCommand::SipAgent {
        generation: String::new(),
        address: String::new(),
        registered: 0,
        extension: 0,
        action: "poll".into(),
        call: String::new(),
        value: "lines-v1".into(),
    };
    let blocked = f.state.join("sip.json.new");
    std::fs::create_dir(&blocked).unwrap();
    assert!(s.run(&f.auth, edit("", SetCount { count: 1 })).is_err());
    std::fs::remove_dir(&blocked).unwrap();
    assert_eq!(s.run(&f.auth, status()).unwrap()["count"], 0);
    let first = s.run(&f.auth, edit("", SetCount { count: 1 })).unwrap();
    assert_eq!(first["issued"].as_array().unwrap().len(), 1);
    let password = first["issued"][0]["password"].as_str().unwrap();
    assert_eq!(password.len(), 24);
    let rev = first["revision"].as_str().unwrap();
    assert!(s
        .run(&f.auth, edit(rev, ResetPassword { extension: 202 }))
        .is_err());
    assert_eq!(
        s.run(&f.auth, edit("", SetCount { count: 2 })).unwrap(),
        json!({"outcome":"stale"})
    );
    let lines = vec![rustsimhub_wire::SipLine {
        extension: 201,
        label: "客厅".into(),
        ring: true,
        outbound: false,
    }];
    s.run(
        &f.auth,
        AuthCommand::SipSetLines {
            token: f.owner.clone(),
            revision: rev.to_owned(),
            lines: lines.clone(),
        },
    )
    .unwrap();
    let observed = s.run(&f.auth, status()).unwrap();
    let rev = observed["policy"]["revision"].as_str().unwrap();
    assert!(observed["account_edits"] == true && !observed.to_string().contains(password));
    let added = s.run(&f.auth, edit(rev, SetCount { count: 3 })).unwrap();
    assert!(!added.to_string().contains(password) && added.get("passwords").is_none());
    let new = added["issued"].as_array().unwrap();
    assert_eq!(new.len(), 2);
    assert_eq!(new[0]["extension"], 202);
    assert_eq!(new[1]["extension"], 203);
    let before = s.run(&f.auth, poll()).unwrap();
    let version = added["revision"].as_str().unwrap();
    let reset = || edit(version, ResetPassword { extension: 202 });
    let mut denied = reset();
    if let AuthCommand::SipEditAccounts { token, .. } = &mut denied {
        *token = "0".repeat(64)
    }
    assert!(s.run(&f.auth, denied).is_err());
    f.calls.with(|m| m.unavailable = true);
    assert!(s.run(&f.auth, reset()).is_err());
    f.calls.with(|m| m.unavailable = false);
    std::fs::create_dir(&blocked).unwrap();
    assert!(s.run(&f.auth, reset()).is_err());
    std::fs::remove_dir(&blocked).unwrap();
    assert!(s.run(&f.auth, poll()).unwrap() == before);
    let result = s.run(&f.auth, reset()).unwrap();
    assert_eq!(result["issued"].as_array().unwrap().len(), 1);
    assert_eq!(result["issued"][0]["extension"], 202);
    assert_eq!(s.run(&f.auth, reset()).unwrap(), json!({"outcome":"stale"}));
    let s = open();
    let after = s.run(&f.auth, poll()).unwrap();
    assert!(before["generation"] != after["generation"]);
    for i in 0..3 {
        assert!(!result
            .to_string()
            .contains(before["passwords"][i].as_str().unwrap()));
        assert_eq!(before["passwords"][i] == after["passwords"][i], i != 1);
    }
    assert!(after["passwords"][1] == result["issued"][0]["password"]);
    assert!(after["passwords"][0] == password);
    let v = result["revision"].as_str().unwrap();
    assert_eq!(
        s.run(&f.auth, edit(v, SetCount { count: 3 })).unwrap(),
        json!({"outcome":"unchanged"})
    );
    let fewer = s.run(&f.auth, edit(v, SetCount { count: 1 })).unwrap();
    assert_eq!(fewer["issued"], json!([]));
    assert_eq!(
        s.run(&f.auth, status()).unwrap()["policy"]["lines"],
        json!(lines)
    );
    let rotated = s
        .run(
            &f.auth,
            edit(fewer["revision"].as_str().unwrap(), ResetAll {}),
        )
        .unwrap();
    assert_eq!(rotated["issued"].as_array().unwrap().len(), 1);
    assert!(rotated["issued"][0]["password"] != password);
    let v = rotated["revision"].as_str().unwrap();
    f.calls.ring("call-1");
    assert!(s.run(&f.auth, edit(v, SetCount { count: 0 })).is_err());
    assert!(s.run(&f.auth, edit(v, ResetAll {})).is_err());
    assert!(s
        .run(&f.auth, edit(v, ResetPassword { extension: 201 }))
        .is_err());
    assert_eq!(s.run(&f.auth, status()).unwrap()["policy"]["revision"], v);
}

#[tokio::test]
async fn sip_legacy_without_policy_is_read_without_rewrite_and_null_or_corrupt_policy_fails_closed()
{
    let f = fixture();
    let open = || sip::Phones::open(&f.state, f.calls.clone());
    let s = open().unwrap();
    s.run(
        &f.auth,
        AuthCommand::SipConfigure {
            token: f.owner.clone(),
            count: 2,
        },
    )
    .unwrap();
    let file = f.state.join("sip.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let old_policy = v.as_object_mut().unwrap().remove("policy").unwrap();
    let bytes = serde_json::to_vec(&v).unwrap();
    std::fs::write(&file, &bytes).unwrap();
    let legacy = open().unwrap();
    let status = legacy
        .run(
            &f.auth,
            AuthCommand::SipStatus {
                token: f.owner.clone(),
            },
        )
        .unwrap();
    assert_eq!(status["policy"]["lines"][0]["ring"], true);
    assert_eq!(status["policy"]["lines"][1]["outbound"], true);
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    v["policy"] = Value::Null;
    std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(open().is_err());
    v["policy"] = old_policy;
    v["policy"]["lines"][1]["extension"] = json!(201);
    std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(open().is_err());
}

#[tokio::test]
async fn sip_rollback_keeps_restricted_lines_off_legacy_gateways() {
    // Exactly the fields that 1.235 deserializes and passes to its SIP agent.
    #[derive(serde::Deserialize)]
    struct Legacy {
        seed: [u8; 32],
        generation: String,
        passwords: Vec<String>,
    }
    let f = fixture();
    let open = || sip::Phones::open(&f.state, f.calls.clone());
    let file = f.state.join("sip.json");
    let old_reader = || {
        let value: Option<Legacy> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let old = value.unwrap();
        assert_eq!(old.generation.len(), 32);
        assert!((1..=3).contains(&old.passwords.len()));
        assert!(old.passwords.iter().all(|p| p.len() == 24));
        old
    };
    let status = || AuthCommand::SipStatus {
        token: f.owner.clone(),
    };
    let set = |state: &sip::Phones, lines| {
        let before = state.run(&f.auth, status()).unwrap();
        state
            .run(
                &f.auth,
                AuthCommand::SipSetLines {
                    token: f.owner.clone(),
                    revision: before["policy"]["revision"].as_str().unwrap().into(),
                    lines,
                },
            )
            .unwrap()
    };
    let agent = || AuthCommand::SipAgent {
        generation: String::new(),
        address: String::new(),
        registered: 0,
        extension: 0,
        action: "poll".into(),
        call: String::new(),
        value: "lines-v1".into(),
    };
    let s = open().unwrap();
    s.run(
        &f.auth,
        AuthCommand::SipConfigure {
            token: f.owner.clone(),
            count: 3,
        },
    )
    .unwrap();
    let before = old_reader();
    let unrestricted: Vec<rustsimhub_wire::SipLine> =
        serde_json::from_value(s.run(&f.auth, status()).unwrap()["policy"]["lines"].clone())
            .unwrap();
    let mut policy = unrestricted.clone();
    policy[0].outbound = false;
    policy[2].ring = false;
    set(&s, policy);
    let after = old_reader();
    assert!(after.seed == before.seed && after.generation == before.generation);
    for (i, pass) in before.passwords.iter().enumerate() {
        assert_eq!(
            pass == &after.passwords[i],
            i == 1,
            "legacy account {}",
            201 + i
        );
    }
    let snapshot = std::fs::read(&file).unwrap();
    // A missing, misassigned or stray credential must never be attached to
    // another phone or mistaken for a pre-policy installation.
    for corruption in 0..6 {
        let mut data: Value = serde_json::from_slice(&snapshot).unwrap();
        match corruption {
            0 => {
                data.as_object_mut().unwrap().remove("restricted_passwords");
            }
            1 => data["restricted_passwords"][0][0] = json!(202),
            2 => data["restricted_passwords"][1][1] = data["passwords"][2].clone(),
            3 => data["restricted_passwords"][1][1] = json!(""),
            4 => {
                data.as_object_mut().unwrap().remove("policy");
            }
            _ => data["restricted_passwords"]
                .as_array_mut()
                .unwrap()
                .push(json!([203, "invalid"])),
        }
        std::fs::write(&file, serde_json::to_vec(&data).unwrap()).unwrap();
        assert!(open().is_err(), "invalid SIP storage case {corruption}");
    }
    std::fs::write(&file, &snapshot).unwrap();
    let reopened = open().unwrap();
    let current = reopened.run(&f.auth, agent()).unwrap();
    assert!(current["passwords"] == json!(before.passwords));
    assert!(current["ring"] == 3 && current["outbound"] == 6);
    let rev = reopened.run(&f.auth, status()).unwrap()["policy"]["revision"]
        .as_str()
        .unwrap()
        .to_owned();
    let reply = reopened
        .run(
            &f.auth,
            AuthCommand::SipEditAccounts {
                token: f.owner.clone(),
                revision: rev,
                change: rustsimhub_wire::SipAccountChange::ResetPassword { extension: 201 },
            },
        )
        .unwrap();
    let pass = reply["issued"][0]["password"].as_str().unwrap();
    let updated = old_reader();
    assert!(updated.passwords[0] != pass && updated.passwords[0] != before.passwords[0]);
    assert!(
        updated.passwords[1] == before.passwords[1] && updated.passwords[2] != before.passwords[2]
    );
    let new = open().unwrap();
    assert!(new.run(&f.auth, agent()).unwrap()["passwords"][0] == pass);
    let public = new.run(&f.auth, status()).unwrap().to_string();
    assert!(!public.contains(pass) && !public.contains("passwords"));
    set(&new, unrestricted);
    let restored = old_reader();
    assert!(restored.passwords[0] == pass && restored.passwords[1..] == before.passwords[1..]);
}

#[test]
fn nas_data_policy_is_current_and_cannot_be_inherited_across_a_swap() {
    let line = serde_json::json!({"cellular_state":"registered","registration":"roaming","boot_stages":{"sim":10}});
    let mut snapshot = serde_json::json!({
        "available":true, "sample_age_seconds":3,
        "cellular":{"registration":"roaming"},
        "data_roaming":{"enabled":false,"available":true,"version":"0".repeat(64)}
    });
    assert_eq!(super::nas_data_policy(&line, &snapshot, 11), None);
    assert_eq!(
        super::nas_data_policy(&line, &snapshot, 40),
        Some("home_only")
    );
    snapshot["data_roaming"]["enabled"] = true.into();
    assert_eq!(
        super::nas_data_policy(&line, &snapshot, 40),
        Some("allowed")
    );
    snapshot["cellular"]["registration"] = "home".into();
    assert_eq!(super::nas_data_policy(&line, &snapshot, 40), None);
    snapshot["cellular"]["registration"] = "roaming".into();
    snapshot["sample_age_seconds"] = 16.into();
    assert_eq!(super::nas_data_policy(&line, &snapshot, 40), None);
    snapshot["sample_age_seconds"] = 1.into();
    snapshot["data_roaming"]["version"] = "".into();
    assert_eq!(super::nas_data_policy(&line, &snapshot, 40), None);
}
