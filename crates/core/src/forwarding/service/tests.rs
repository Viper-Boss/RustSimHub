// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::forwarding::tests::{wire_outcome, Fixture, CHANGE, REQUEST};
use std::{
    os::unix::fs::{symlink, PermissionsExt},
    sync::atomic::{AtomicUsize, Ordering},
};
use tokio::net::UnixStream;
use zbus::object_server::SignalEmitter;

#[derive(Clone, Copy)]
enum Mode {
    Done,
    Failed,
    Timeout,
    LostReply,
    WrongPath,
    WrongOwner,
    OldReport,
    ChangePolicy,
}
struct Bus {
    reads: AtomicUsize,
    change: bool,
}
#[zbus::interface(name = "org.freedesktop.DBus")]
impl Bus {
    fn get_name_owner(&self, name: &str) -> zbus::names::OwnedUniqueName {
        assert_eq!(name, NAME);
        let n = self.reads.fetch_add(1, Ordering::SeqCst);
        if self.change && n > 0 {
            ":1.81"
        } else {
            ":1.80"
        }
        .try_into()
        .unwrap()
    }
}
struct Manager {
    calls: Arc<AtomicUsize>,
    mode: Mode,
    report: PathBuf,
    controller: Controller,
    auth: Arc<Mutex<Auth>>,
    token: String,
}
#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Manager {
    fn subscribe(&self) {}
    async fn start_unit(
        &self,
        unit: &str,
        mode: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<OwnedObjectPath> {
        assert!([RECONCILE, STATUS].contains(&unit));
        assert_eq!(mode, "fail");
        self.calls.fetch_add(1, Ordering::SeqCst);
        // Real re-entrant Core dispatch proves no Auth/Management lock was
        // held across the DBus await. All data is synthetic; not PID1 proof.
        // A page poll may hold a lock for an instant, but a lock held across the
        // call never clears and still fails here.
        let mut attempts = 0;
        while let Err(error) = self
            .controller
            .passive_request(
                self.auth.clone(),
                AuthCommand::ForwardingStatus {
                    token: self.token.clone(),
                },
            )
            .await
        {
            attempts += 1;
            if !matches!(error, Error::Busy) || attempts == 100 {
                return Err(zbus::fdo::Error::Failed("locked".into()));
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let snapshot = {
            let mut a = self.auth.lock().unwrap();
            let mut s = self.controller.0.lock().unwrap();
            Snapshot::new(&mut a, &mut s, &self.token).unwrap().0
        };
        let now = uptime().unwrap();
        let value = json!({"format":1,"boot_id":boot().unwrap(),"core_instance":snapshot.core,
            "generation":snapshot.generation,"binding_sha256":snapshot.digest().unwrap(),
            "sample_uptime_ms":if matches!(self.mode,Mode::OldReport){0}else{now},
            "state":if snapshot.enabled{"running"}else{"disabled"},"process_state_verified":true,
            "worker_pid":if snapshot.enabled{Some(12345u32)}else{None}});
        fs::write(&self.report, serde_json::to_vec(&value).unwrap()).unwrap();
        fs::set_permissions(&self.report, fs::Permissions::from_mode(0o640)).unwrap();
        if matches!(self.mode, Mode::ChangePolicy) {
            self.controller
                .passive_request(
                    self.auth.clone(),
                    AuthCommand::SetForwardingEnabled {
                        token: self.token.clone(),
                        expected_generation: snapshot.generation,
                        request_id: CHANGE.into(),
                        enabled: !snapshot.enabled,
                    },
                )
                .await
                .unwrap();
        }
        let path: OwnedObjectPath = "/org/freedesktop/systemd1/job/17".try_into().unwrap();
        if !matches!(self.mode, Mode::Timeout) {
            let sent = if matches!(self.mode, Mode::WrongPath) {
                "/org/freedesktop/systemd1/job/18".try_into().unwrap()
            } else {
                path.clone()
            };
            Self::job_removed(
                &emitter,
                17,
                &sent,
                unit,
                if matches!(self.mode, Mode::Failed) {
                    "failed"
                } else {
                    "done"
                },
            )
            .await
            .unwrap();
        }
        if matches!(self.mode, Mode::LostReply) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        Ok(path)
    }
    #[zbus(signal)]
    async fn job_removed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        job: &OwnedObjectPath,
        unit: &str,
        result: &str,
    ) -> zbus::Result<()>;
}
fn token(f: &Fixture) -> String {
    match f.configure(0, REQUEST, false) {
        AuthCommand::ForwardingConfigure { token, .. } => token,
        _ => unreachable!(),
    }
}
async fn managed(
    f: &mut Fixture,
    mode: Mode,
) -> (zbus::Connection, Arc<AtomicUsize>, tempfile::TempDir) {
    let directory = tempfile::tempdir().unwrap();
    fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let report = directory.path().join("status.json");
    let calls = Arc::new(AtomicUsize::new(0));
    let (a, b) = UnixStream::pair().unwrap();
    let server = zbus::connection::Builder::unix_stream(a)
        .server(zbus::Guid::generate())
        .unwrap()
        .p2p()
        .serve_at(
            "/org/freedesktop/DBus",
            Bus {
                reads: AtomicUsize::new(0),
                change: matches!(mode, Mode::WrongOwner),
            },
        )
        .unwrap()
        .serve_at(
            PATH,
            Manager {
                calls: calls.clone(),
                mode,
                report: report.clone(),
                controller: f.control.clone(),
                auth: f.auth.clone(),
                token: token(f),
            },
        )
        .unwrap();
    let client = zbus::connection::Builder::unix_stream(b).p2p();
    let (server, client) = tokio::join!(server.build(), client.build());
    let server = server.unwrap();
    server.set_unique_name(":1.80").unwrap();
    f.control.1 = Some(Arc::new(Coordinator {
        slot: AsyncMutex::new(()),
        units: [RECONCILE.into(), STATUS.into()],
        report: REPORT.into(),
        recovery: Mutex::new(RecoveryScheduler::new(AUTO_RECOVERY_BACKOFF_MS)),
        test: Some(TestContext {
            connection: client.unwrap(),
            report,
            uid: rustix::process::geteuid().as_raw(),
            budget: if matches!(mode, Mode::Timeout | Mode::WrongPath | Mode::LostReply) {
                Duration::from_millis(400)
            } else {
                Duration::from_secs(4)
            },
            poll_interval: AUTO_RECOVERY_POLL_INTERVAL,
        }),
    }));
    (server, calls, directory)
}
#[tokio::test]
async fn real_core_dispatch_requires_exact_successful_job_and_fresh_report() {
    for mode in [
        Mode::Done,
        Mode::Failed,
        Mode::Timeout,
        Mode::LostReply,
        Mode::WrongPath,
        Mode::WrongOwner,
        Mode::OldReport,
    ] {
        let mut f = Fixture::new();
        let (_server, calls, _directory) = managed(&mut f, mode).await;
        let result = f.request(f.configure(0, REQUEST, true)).await;
        assert_eq!(result["configuration_applied"], true, "{result}");
        assert_eq!(result["request_id"], REQUEST);
        assert_eq!(result["generation"], 1);
        assert_eq!(
            result["process_state_verified"],
            matches!(mode, Mode::Done),
            "{result}"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(!result.to_string().contains("synthetic-bearer-secret"));
        assert_eq!(
            f.control
                .0
                .lock()
                .unwrap()
                .queue
                .as_ref()
                .unwrap()
                .status()
                .unwrap()
                .generation,
            1
        );
        if matches!(mode, Mode::Done) {
            let retry = f.request(f.configure(0, REQUEST, true)).await;
            assert_eq!(retry["generation"], 1);
            assert_eq!(retry["process_state_verified"], true);
        }
    }
}
#[tokio::test]
async fn paired_client_and_concurrent_writes_cannot_admit_or_replace_a_job() {
    let mut f = Fixture::new();
    let (_server, calls, _directory) = managed(&mut f, Mode::Timeout).await;
    let delegated = crate::forwarding::tests::delegated(&f);
    assert_eq!(
        f.request(AuthCommand::ForwardingStatus {
            token: delegated.clone()
        })
        .await["error"],
        "denied"
    );
    assert_eq!(
        f.request(AuthCommand::SetForwardingEnabled {
            token: delegated,
            expected_generation: 0,
            request_id: REQUEST.into(),
            enabled: false
        })
        .await["error"],
        "denied"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!f.state.path().join("forwarding").exists());
    let c = f.control.clone();
    let a = f.auth.clone();
    let command = f.configure(0, REQUEST, true);
    let pending = tokio::spawn(async move { c.request(a, command).await.unwrap() });
    timeout(Duration::from_secs(1), async {
        while calls.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let second = f.request(f.configure(1, CHANGE, false)).await;
    // Owner contention is retryable but a delegated session above is denied.
    // The second intent must remain unapplied.
    assert_eq!(second["error"], "busy");
    let first = pending.await.unwrap();
    assert_eq!(first["configuration_applied"], true);
    assert_eq!(first["service_action"], "unconfirmed");
    assert_eq!(first["process_state_verified"], false);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        f.control
            .0
            .lock()
            .unwrap()
            .queue
            .as_ref()
            .unwrap()
            .status()
            .unwrap()
            .generation,
        1
    );
}
#[tokio::test]
async fn concurrent_policy_change_and_invalid_commands_never_return_verified() {
    let mut f = Fixture::new();
    let (_server, calls, _directory) = managed(&mut f, Mode::ChangePolicy).await;
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["error"],
        "denied"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let bad = f
        .request(AuthCommand::ForwardingStatus {
            token: "0".repeat(64),
        })
        .await;
    assert_eq!(bad["error"], "denied");
    let mut command = f.configure(2, REQUEST, false);
    if let AuthCommand::ForwardingConfigure { policy, .. } = &mut command {
        *policy = json!({"enabled":true});
    }
    assert_eq!(f.request(command).await["error"], "denied");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn default_off_can_be_verified_without_creating_an_outbox_or_forwarding_process() {
    let mut f = Fixture::new();
    let (_server, calls, _directory) = managed(&mut f, Mode::Done).await;
    let result = f
        .request(AuthCommand::ForwardingStatus { token: token(&f) })
        .await;
    assert_eq!(result["process_state_verified"], true, "{result}");
    assert_eq!(result["owner_session_management"], true);
    assert_eq!(result["state"], "disabled");
    assert!(!f.state.path().join("forwarding").exists());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // The fake DBus manager supplies a report; actual no-PID proof is X1F,
    // not inferred from this fixture's JSON. Rules/receipt reads stay passive.
    f.request(AuthCommand::ForwardingRules { token: token(&f) })
        .await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn quick_probe_owns_start_and_cleanup_without_changing_the_saved_policy() {
    let mut f = Fixture::new();
    let (_server, calls, _directory) = managed(&mut f, Mode::Done).await;
    f.request(f.configure(0, REQUEST, false)).await;
    let before = calls.load(Ordering::SeqCst);
    let target = {
        let s = f.control.0.lock().unwrap();
        s.queue.as_ref().unwrap().policy_view().unwrap().targets[0]
            .id
            .clone()
    };
    let command = || AuthCommand::ForwardingQuickTest {
        token: token(&f),
        expected_generation: 1,
        request_id: CHANGE.into(),
        target_id: target.clone(),
    };
    let accepted = f.request(command()).await;
    assert_eq!(accepted["accepted"], true);
    assert_eq!(accepted["receipt"]["state"], "in_flight");
    assert!(matches!(
        f.control.health_locked(&f.auth.lock().unwrap(), &mut |_| {
            panic!("active probe must block update health")
        }),
        Err(rustsimhub_core::update_health::Error::Busy)
    ));
    let duplicate = f.request(command()).await;
    // A concurrent Root snapshot may make the nonblocking Auth admission Busy;
    // either result must leave the one durable receipt and one start intact.
    assert!(
        duplicate["accepted"] == true || duplicate["error"] == "busy",
        "{duplicate}"
    );
    f.incoming("during-probe");
    {
        let a = f.auth.lock().unwrap();
        let mut s = f.control.0.lock().unwrap();
        let q = s.queue.as_mut().unwrap();
        assert_eq!(q.capture_current(&a, &f.store.handle(), 1).unwrap(), 0);
        let claim = q.claim_current(&a, &f.store.handle(), 1).unwrap().unwrap();
        let binding = q.current_binding(&a).unwrap();
        q.finish(&binding, &claim, rustsimhub_forwarder::State::Confirmed)
            .unwrap();
    }
    let result = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let r = f
                .request(AuthCommand::ForwardingTestRequest {
                    token: token(&f),
                    request_id: CHANGE.into(),
                })
                .await;
            if r["quick_active"] == false {
                break r;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(result["receipt"]["state"], "confirmed");
    assert_eq!(result["automatic_stop_verified"], true);
    f.control
        .health_locked(&f.auth.lock().unwrap(), &mut |lease| {
            assert!(lease.queue_owned);
            assert!(lease.admitted_generation.is_none());
            Ok(())
        })
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), before + 2);
    let replay = f.request(command()).await;
    assert_eq!(replay["accepted"], true);
    assert_eq!(replay["receipt"], result["receipt"]);
    assert_eq!(calls.load(Ordering::SeqCst), before + 2);
    let s = f.control.0.lock().unwrap();
    let q = s.queue.as_ref().unwrap();
    assert!(!q.status().unwrap().enabled);
    assert_eq!(q.status().unwrap().generation, 1);
    assert_eq!(q.receipts(0, 16).unwrap().len(), 1);
}

#[tokio::test]
async fn probe_cleanup_waits_for_a_page_poll_instead_of_reporting_an_unverified_stop() {
    let mut f = Fixture::new();
    let (_server, calls, _directory) = managed(&mut f, Mode::Done).await;
    f.request(f.configure(0, REQUEST, false)).await;
    f.control.0.lock().unwrap().quick = Some(CHANGE.into());
    let before = calls.load(Ordering::SeqCst);
    let auth = f.auth.clone();
    let (ready, held) = std::sync::mpsc::sync_channel(0);
    let holder = std::thread::spawn(move || {
        let _guard = auth.lock().unwrap();
        ready.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(200));
    });
    held.recv().unwrap();
    let service = f.control.1.clone().unwrap();
    assert!(service
        .cleanup_probe(&f.control, f.auth.clone(), CHANGE)
        .await
        .unwrap());
    holder.join().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), before + 1);
}

#[tokio::test]
async fn failed_quick_start_still_retires_its_probe_and_never_claims_stop_success() {
    for mode in [Mode::Failed, Mode::LostReply] {
        let mut f = Fixture::new();
        f.request(f.configure(0, REQUEST, false)).await;
        let (_server, calls, _directory) = managed(&mut f, mode).await;
        let target = f
            .control
            .0
            .lock()
            .unwrap()
            .queue
            .as_ref()
            .unwrap()
            .policy_view()
            .unwrap()
            .targets[0]
            .id
            .clone();
        let r = f
            .request(AuthCommand::ForwardingQuickTest {
                token: token(&f),
                expected_generation: 1,
                request_id: CHANGE.into(),
                target_id: target,
            })
            .await;
        assert_eq!(r["accepted"], true);
        let result = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let r = f
                    .request(AuthCommand::ForwardingTestRequest {
                        token: token(&f),
                        request_id: CHANGE.into(),
                    })
                    .await;
                if r["quick_active"] == false {
                    break r;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(result["receipt"]["state"], "cancelled");
        assert_eq!(result["automatic_stop_verified"], false);
        assert!(matches!(
            f.control.health_locked(&f.auth.lock().unwrap(), &mut |_| {
                panic!("unverified cleanup must block update health")
            }),
            Err(rustsimhub_core::update_health::Error::Busy)
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(
            !f.control
                .0
                .lock()
                .unwrap()
                .queue
                .as_ref()
                .unwrap()
                .status()
                .unwrap()
                .enabled
        );
    }
}
#[test]
fn root_report_metadata_and_all_binding_fields_are_checked() {
    let f = Fixture::new();
    let (snap, _) = Snapshot::new(
        &mut f.auth.lock().unwrap(),
        &mut f.control.0.lock().unwrap(),
        &token(&f),
    )
    .unwrap();
    let value = json!({"format":1,"boot_id":"boot","core_instance":snap.core,"generation":0,
        "binding_sha256":null,"sample_uptime_ms":100,"state":"disabled","process_state_verified":true,"worker_pid":null});
    let valid: Report = serde_json::from_value(value.clone()).unwrap();
    assert!(verified(&snap, &valid, 100, "boot", 101).unwrap());
    for (field, bad) in [
        ("format", json!(2)),
        ("boot_id", json!("other")),
        ("core_instance", json!("other")),
        ("generation", json!(1)),
        ("binding_sha256", json!(vec![0; 32])),
        ("sample_uptime_ms", json!(99)),
        ("sample_uptime_ms", json!(102)),
        ("state", json!("running")),
        ("process_state_verified", json!(false)),
        ("worker_pid", json!(9)),
    ] {
        let mut v = value.clone();
        v[field] = bad;
        assert!(!verified(&snap, &serde_json::from_value(v).unwrap(), 100, "boot", 101).unwrap());
    }
    assert!(!verified(&snap, &valid, 100, "boot", 10_101).unwrap());
    let directory = tempfile::tempdir().unwrap();
    fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let path = directory.path().join("status.json");
    fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let uid = rustix::process::geteuid().as_raw();
    assert!(read_report(&path, uid).is_ok());
    assert!(read_report(&path, uid + 1).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o660)).unwrap();
    assert!(read_report(&path, uid).is_err());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let second = directory.path().join("second");
    fs::hard_link(&path, &second).unwrap();
    assert!(read_report(&path, uid).is_err());
    fs::remove_file(&second).unwrap();
    fs::rename(&path, &second).unwrap();
    symlink(&second, &path).unwrap();
    assert!(read_report(&path, uid).is_err());
    assert_eq!(job_id("/org/freedesktop/systemd1/job/17"), Some(17));
    for invalid in [
        "/other/17",
        "/org/freedesktop/systemd1/job/0",
        "/org/freedesktop/systemd1/job/017",
    ] {
        assert_eq!(job_id(invalid), None);
    }
}

#[test]
fn recovery_keeps_retrying_slowly_and_ignores_a_worker_that_only_starts() {
    let mut sched = RecoveryScheduler::new(AUTO_RECOVERY_BACKOFF_MS);
    let (b1, b2) = ([1u8; 32], [2u8; 32]);
    assert_eq!(sched.report(0, 1, Some(b1)), Value::Null);
    assert_eq!(sched.poll(1_000, 1, b1, 1, None), RecoveryDecision::Wait);
    assert_eq!(
        sched.report(2_000, 1, Some(b1)),
        json!({"attempts":0,"observing":false,"last_attempt_seconds":null,"next_attempt_seconds":14})
    );
    // Three quick attempts, then one every five minutes for as long as needed.
    let mut now = 1_000;
    for (n, delay) in [15_000, 60_000, 180_000, 300_000, 300_000, 300_000]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            sched.poll(now + delay - 1, 1, b1, 1, None),
            RecoveryDecision::Wait
        );
        now += delay;
        assert_eq!(
            sched.poll(now, 1, b1, 1, None),
            RecoveryDecision::Attempt(n as u8 + 1)
        );
        assert_eq!(sched.poll(now, 1, b1, 1, None), RecoveryDecision::Wait);
    }
    // A worker which starts and dies keeps a lease for up to 30 seconds. That
    // must neither clear the attempts nor count towards a later healthy period.
    sched.observe_healthy(now, None);
    sched.observe_healthy(now + 30_000, None);
    let report = sched.report(now + 30_000, 1, Some(b1));
    assert_eq!(report["attempts"], 6);
    assert_eq!(report["observing"], true);
    assert_eq!(report["next_attempt_seconds"], Value::Null);
    assert_eq!(
        sched.poll(now + 35_000, 1, b1, 1, None),
        RecoveryDecision::Wait
    );
    sched.observe_healthy(now + 40_000, None);
    sched.observe_healthy(now + 99_999, None);
    assert_eq!(sched.report(now + 99_999, 1, Some(b1))["attempts"], 6);
    sched.observe_healthy(now + 100_000, None);
    assert_eq!(sched.report(now + 100_000, 1, Some(b1)), Value::Null);

    // One confirmed delivery restores the quick schedule. A clock correction
    // that hides or lowers the timestamp does not.
    let start = |sched: &mut RecoveryScheduler, at| {
        assert_eq!(sched.poll(at, 1, b1, 1, Some(50)), RecoveryDecision::Wait);
        assert_eq!(
            sched.poll(at + 15_000, 1, b1, 1, Some(50)),
            RecoveryDecision::Attempt(1)
        );
    };
    start(&mut sched, 2_000_000);
    sched.observe_healthy(2_016_000, None);
    sched.observe_healthy(2_017_000, Some(49));
    assert_eq!(sched.report(2_017_000, 1, Some(b1))["attempts"], 1);
    sched.observe_healthy(2_018_000, Some(51));
    assert_eq!(sched.report(2_018_000, 1, Some(b1)), Value::Null);

    // A policy, owner or SIM change starts over instead of inheriting attempts.
    for (generation, binding, line) in [(2, b1, 1), (1, b2, 1), (1, b1, 2)] {
        sched.reset();
        start(&mut sched, 3_000_000);
        assert_eq!(
            sched.poll(3_100_000, generation, binding, line, Some(50)),
            RecoveryDecision::Wait
        );
        assert_eq!(
            sched.report(3_100_000, generation, Some(binding))["attempts"],
            0
        );
    }
}

#[tokio::test]
async fn recover_and_status_timeout_preserve_in_flight_lease_and_retire_marks_unknown() {
    use rustsimhub_forwarder::{worker_ipc as wire, DeliveryOutcome, Failure, Secret, State};
    let mut f = Fixture::new();
    let (_server, calls, _directory) = managed(&mut f, Mode::Done).await;
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["generation"],
        1
    );
    f.incoming("in-flight message");
    f.incoming("queued second message");
    let grant = f
        .control
        .private_request(f.auth.clone(), ipc::Route::Root, wire::Command::Grant {})
        .await
        .unwrap();
    let lease = Secret::new(grant["lease"].as_str().unwrap().into());
    let lease_sha256: [u8; 32] = serde_json::from_value(grant["lease_sha256"].clone()).unwrap();
    let acquired = f
        .control
        .private_request(
            f.auth.clone(),
            ipc::Route::Worker,
            wire::Command::Acquire {
                lease: Secret::new(grant["lease"].as_str().unwrap().into()),
            },
        )
        .await
        .unwrap();
    let claim: rustsimhub_forwarder::Claim =
        serde_json::from_value(acquired["claim"].clone()).unwrap();

    // 1) Stale page (wrong generation) is rejected without disturbing lease/in_flight.
    assert_eq!(
        f.request(AuthCommand::ForwardingRecover {
            token: token(&f),
            expected_generation: 2,
        })
        .await["error"],
        "denied"
    );
    assert_eq!(
        f.control
            .private_request(f.auth.clone(), ipc::Route::Root, wire::Command::State {})
            .await
            .unwrap()["lease_active"],
        true
    );

    // 2) Clicking recover while delivery is in_flight must NOT drop the worker lease.
    let recovered = f
        .request(AuthCommand::ForwardingRecover {
            token: token(&f),
            expected_generation: 1,
        })
        .await;
    assert_eq!(recovered["state"], "running", "{recovered}");
    assert_eq!(recovered["in_flight"], 1);
    assert_eq!(recovered["queued"], 1);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        f.control
            .private_request(f.auth.clone(), ipc::Route::Root, wire::Command::State {})
            .await
            .unwrap()["lease_active"],
        true
    );

    // 3) Status probe timeout must NOT drop the worker lease or lose the in_flight claim.
    let (_timeout_server, _timeout_calls, _timeout_dir) = managed(&mut f, Mode::Timeout).await;
    let timed_out = f
        .request(AuthCommand::ForwardingStatus { token: token(&f) })
        .await;
    assert_eq!(timed_out["process_state_verified"], false);
    assert_eq!(timed_out["in_flight"], 1);
    assert_eq!(
        f.control
            .private_request(f.auth.clone(), ipc::Route::Root, wire::Command::State {})
            .await
            .unwrap()["lease_active"],
        true
    );

    // 4) When supervisor confirms the worker is dead and calls Retire, the in_flight
    // claim becomes Unknown (never re-sent) and unblocks the second queued message.
    let retired = f
        .control
        .private_request(
            f.auth.clone(),
            ipc::Route::Root,
            wire::Command::Retire { lease_sha256 },
        )
        .await
        .unwrap();
    assert_eq!(retired["revoked"], true);
    let after_retire = f
        .control
        .private_request(f.auth.clone(), ipc::Route::Root, wire::Command::State {})
        .await
        .unwrap();
    assert_eq!(after_retire["in_flight"], 0);
    assert_eq!(after_retire["unknown"], 1);
    assert_eq!(after_retire["queued"], 1);

    // Replacement worker can claim ONLY the second message; first stays Unknown.
    let grant2 = f
        .control
        .private_request(f.auth.clone(), ipc::Route::Root, wire::Command::Grant {})
        .await
        .unwrap();
    let lease2 = Secret::new(grant2["lease"].as_str().unwrap().into());
    let second = f
        .control
        .private_request(
            f.auth.clone(),
            ipc::Route::Worker,
            wire::Command::Acquire {
                lease: Secret::new(grant2["lease"].as_str().unwrap().into()),
            },
        )
        .await
        .unwrap();
    let claim2: rustsimhub_forwarder::Claim =
        serde_json::from_value(second["claim"].clone()).unwrap();
    assert_ne!(claim2.id, claim.id);
    // Late finish from old worker lease is rejected; second claim can finish normally.
    assert!(f
        .control
        .private_request(
            f.auth.clone(),
            ipc::Route::Worker,
            wire::Command::Finish {
                lease,
                attempt_id: claim.attempt_id,
                outcome: wire_outcome(DeliveryOutcome::NotSubmitted {
                    reason: Failure::Connect,
                }),
            },
        )
        .await
        .is_err());
    let done = f
        .control
        .private_request(
            f.auth.clone(),
            ipc::Route::Worker,
            wire::Command::Finish {
                lease: lease2,
                attempt_id: claim2.attempt_id,
                outcome: wire_outcome(DeliveryOutcome::Unknown {
                    status: None,
                    reason: Failure::Unconfirmed,
                }),
            },
        )
        .await
        .unwrap();
    assert_eq!(done["state"], json!(State::Unknown));
}

#[tokio::test]
async fn background_recovery_detects_new_sms_outlasts_an_outage_and_aborts_on_disable() {
    let mut f = Fixture::new();
    let (_server, calls, _directory) = managed(&mut f, Mode::Done).await;
    assert_eq!(
        f.request(f.configure(0, REQUEST, true)).await["generation"],
        1
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Empty queue (queued == 0), worker stopped (no lease), new SMS arrives, NO browser open!
    f.incoming("new sms while worker stopped");
    let coordinator = f.control.1.as_ref().unwrap().clone();
    {
        let mut sched = coordinator.recovery.lock().unwrap();
        *sched = RecoveryScheduler::new([20, 40, 80, 100]);
    }
    let t0 = uptime().unwrap();
    assert_eq!(
        coordinator
            .recovery_tick(&f.control, f.auth.clone(), t0)
            .await,
        RecoveryTick::Waiting
    );
    assert_eq!(
        coordinator
            .recovery_tick(&f.control, f.auth.clone(), t0 + 25)
            .await,
        RecoveryTick::Recovered(1)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // The started worker never took a lease: the attempt stays counted.
    assert_eq!(
        coordinator
            .recovery_tick(&f.control, f.auth.clone(), t0 + 30)
            .await,
        RecoveryTick::Waiting
    );
    let status = f
        .request(AuthCommand::ForwardingStatus { token: token(&f) })
        .await;
    assert_eq!(status["recovery"]["attempts"], 1, "{status}");
    assert_eq!(status["recovery"]["observing"], true);

    // An outage longer than the quick attempts still recovers by itself, with
    // the same message queued and no browser request in between.
    let (_fail_server, fail_calls, _fail_dir) = managed(&mut f, Mode::Failed).await;
    let fail_coord = f.control.1.as_ref().unwrap().clone();
    *fail_coord.recovery.lock().unwrap() = RecoveryScheduler::new([20, 40, 80, 100]);
    let t = uptime().unwrap();
    for (at, expected) in [
        (0, RecoveryTick::Waiting),
        (20, RecoveryTick::Failed(1)),
        (60, RecoveryTick::Failed(2)),
        (140, RecoveryTick::Failed(3)),
        (239, RecoveryTick::Waiting),
        (240, RecoveryTick::Failed(4)),
        (340, RecoveryTick::Failed(5)),
    ] {
        assert_eq!(
            fail_coord
                .recovery_tick(&f.control, f.auth.clone(), t + at)
                .await,
            expected
        );
    }
    assert_eq!(fail_calls.load(Ordering::SeqCst), 5);
    let scheduler = std::mem::replace(
        &mut *fail_coord.recovery.lock().unwrap(),
        RecoveryScheduler::new([20, 40, 80, 100]),
    );
    let (_back_server, back_calls, _back_dir) = managed(&mut f, Mode::Done).await;
    let back = f.control.1.as_ref().unwrap().clone();
    *back.recovery.lock().unwrap() = scheduler;
    assert_eq!(
        back.recovery_tick(&f.control, f.auth.clone(), t + 440)
            .await,
        RecoveryTick::Recovered(6)
    );
    assert_eq!(back_calls.load(Ordering::SeqCst), 1);

    // Concurrent disable during recovery aborts cleanly.
    let (_race_server, _race_calls, _race_dir) = managed(&mut f, Mode::ChangePolicy).await;
    let race_coord = f.control.1.as_ref().unwrap().clone();
    {
        let mut sched = race_coord.recovery.lock().unwrap();
        *sched = RecoveryScheduler::new([10, 20, 40, 40]);
    }
    let t1 = uptime().unwrap();
    assert_eq!(
        race_coord
            .recovery_tick(&f.control, f.auth.clone(), t1)
            .await,
        RecoveryTick::Waiting
    );
    assert_eq!(
        race_coord
            .recovery_tick(&f.control, f.auth.clone(), t1 + 15)
            .await,
        RecoveryTick::Aborted
    );
    // Policy is now disabled, so further ticks stay Idle.
    assert_eq!(
        race_coord
            .recovery_tick(&f.control, f.auth.clone(), t1 + 100)
            .await,
        RecoveryTick::Idle
    );
}

#[tokio::test]
async fn explicit_recovery_reconciles_without_mutating_generation_and_rejects_disabled_or_stale() {
    let mut f = Fixture::new();
    let (_server, calls, _directory) = managed(&mut f, Mode::Done).await;
    // Disabled policy cannot be recovered.
    assert_eq!(
        f.request(AuthCommand::ForwardingRecover {
            token: token(&f),
            expected_generation: 1,
        })
        .await["error"],
        "denied"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let configured = f.request(f.configure(0, REQUEST, true)).await;
    assert_eq!(configured["generation"], 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // Stale generation is refused without admitting a Root job.
    assert_eq!(
        f.request(AuthCommand::ForwardingRecover {
            token: token(&f),
            expected_generation: 2,
        })
        .await["error"],
        "denied"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // Matching enabled generation reconciles and keeps generation unchanged.
    let recovered = f
        .request(AuthCommand::ForwardingRecover {
            token: token(&f),
            expected_generation: 1,
        })
        .await;
    assert_eq!(recovered["generation"], 1, "{recovered}");
    assert_eq!(recovered["enabled"], true);
    assert_eq!(recovered["state"], "running");
    assert_eq!(recovered["process_state_verified"], true);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    // Concurrent disable while recovering fails closed (Mode::ChangePolicy).
    let (_server2, _calls2, _directory2) = managed(&mut f, Mode::ChangePolicy).await;
    let raced = f
        .request(AuthCommand::ForwardingRecover {
            token: token(&f),
            expected_generation: 1,
        })
        .await;
    assert_eq!(raced["error"], "denied", "{raced}");
}
