// SPDX-License-Identifier: AGPL-3.0-only
//! Real Auth and production filesystem/coordination, with an explicit Root-status emulator.
use super::*;
use ed25519_dalek::{Signer, SigningKey};
use rustsimhub_auth::Identity;
use rustsimhub_storage::Store;
use std::{os::unix::fs::PermissionsExt, sync::atomic::AtomicUsize};
thread_local! {
    pub(super) static CLOCK_ADVANCE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
pub(super) fn aged_test_clock() -> impl Drop {
    struct Reset(u64);
    impl Drop for Reset {
        fn drop(&mut self) {
            CLOCK_ADVANCE.with(|offset| offset.set(self.0));
        }
    }
    Reset(CLOCK_ADVANCE.with(|offset| offset.replace(channel::HEARTBEAT_MS + 1)))
}
fn directory(mode: u32) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(mode)).unwrap();
    d
}
pub(super) struct Fixture {
    pub(super) runtime: Runtime,
    pub(super) auth: Arc<Mutex<Auth>>,
    pub(super) token: String,
    pub(super) dirs: Vec<tempfile::TempDir>,
    pub(super) _store: Store,
}
struct NoCalls {
    checks: AtomicUsize,
    fail: bool,
}
impl Idle for NoCalls {
    async fn check(&self, _token: &str) -> Result<()> {
        self.checks.fetch_add(1, Ordering::SeqCst);
        if self.fail {
            Err(Error::Busy)
        } else {
            Ok(())
        }
    }
    async fn device(&self, _setup: Arc<Mutex<rustsimhub_auth::LocalSetup>>) -> Result<()> {
        self.check("").await
    }
}
fn idle() -> NoCalls {
    NoCalls {
        checks: AtomicUsize::new(0),
        fail: false,
    }
}
#[tokio::test]
async fn operation_lookup_is_read_only_exact_and_retains_closed_proof_after_runtime_restart() {
    let f = fixture();
    let key = "lookup-parent";
    let started = f
        .runtime
        .start(f.auth.clone(), f.token.clone(), key.into(), &idle())
        .await
        .unwrap();
    assert_eq!(started["request_key_sha256"], hash(key.as_bytes()));
    let before = f.runtime.input.read(Slot::Hint).unwrap().unwrap();
    let v = f
        .runtime
        .operation_status(f.auth.clone(), f.token.clone(), hash(key.as_bytes()))
        .await
        .unwrap();
    assert_eq!(v["operation_id"], started["operation_id"]);
    assert_eq!(v["known"], true);
    assert_eq!(f.runtime.input.read(Slot::Hint).unwrap().unwrap(), before);
    root_status(&f, State::Closed, |_| {});
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    let runtime = Runtime::with_coordination(
        f.runtime.input.clone(),
        f.runtime.output.clone(),
        f.runtime.journal.clone(),
        Arc::new(crate::coordination::Coordination::default()),
    )
    .unwrap();
    let v = runtime
        .operation_status(f.auth.clone(), f.token.clone(), hash(key.as_bytes()))
        .await
        .unwrap();
    assert_eq!(v["state"], "closed");
    assert_eq!(v["historical"], true);
    assert_eq!(v["operation_id"], started["operation_id"]);
    let absent = runtime
        .operation_status(f.auth.clone(), f.token.clone(), "f".repeat(64))
        .await
        .unwrap();
    assert_eq!(absent["known"], false);
    assert_eq!(absent["not_found_is_not_proof"], true);
    assert!(runtime
        .operation_status(f.auth.clone(), f.token.clone(), "../intent".into())
        .await
        .is_err());
    assert!(runtime
        .operation_status(f.auth.clone(), "0".repeat(64), hash(key.as_bytes()))
        .await
        .is_err());
}
#[tokio::test]
async fn root_refusal_is_shown_live_and_after_restart_but_only_on_a_verified_close() {
    use rustsimhub_setup_ap::transaction::Refusal;
    let f = fixture();
    let key = "refused-parent";
    f.runtime
        .start(f.auth.clone(), f.token.clone(), key.into(), &idle())
        .await
        .unwrap();
    // A refusal on a non-closed receipt is invalid and ignored: the operation stays open.
    root_status(&f, State::Starting, |s| {
        s.refusal = Some(Refusal::StationSaved)
    });
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    let live = f
        .runtime
        .operation_status(f.auth.clone(), f.token.clone(), hash(key.as_bytes()))
        .await
        .unwrap();
    assert_ne!(live["state"], "closed");
    assert!(live["refusal"].is_null());
    root_status(&f, State::Closed, |s| {
        s.refusal = Some(Refusal::StationConnected)
    });
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    let live = f
        .runtime
        .operation_status(f.auth.clone(), f.token.clone(), hash(key.as_bytes()))
        .await
        .unwrap();
    assert_eq!(live["state"], "closed");
    assert_eq!(live["refusal"], "station_connected");
    let runtime = Runtime::with_coordination(
        f.runtime.input.clone(),
        f.runtime.output.clone(),
        f.runtime.journal.clone(),
        Arc::new(crate::coordination::Coordination::default()),
    )
    .unwrap();
    let historical = runtime
        .operation_status(f.auth.clone(), f.token.clone(), hash(key.as_bytes()))
        .await
        .unwrap();
    assert_eq!(historical["historical"], true);
    assert_eq!(historical["state"], "closed");
    assert_eq!(historical["refusal"], "station_connected");
}
#[tokio::test]
async fn a_close_without_refusal_reports_none() {
    let f = fixture();
    let key = "plain-close";
    f.runtime
        .start(f.auth.clone(), f.token.clone(), key.into(), &idle())
        .await
        .unwrap();
    root_status(&f, State::Closed, |_| {});
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    let v = f
        .runtime
        .operation_status(f.auth.clone(), f.token.clone(), hash(key.as_bytes()))
        .await
        .unwrap();
    assert_eq!(v["state"], "closed");
    assert!(v["refusal"].is_null());
}
pub(super) fn fixture() -> Fixture {
    let data = directory(0o700);
    let identity = directory(0o700);
    let input = directory(0o2750);
    let output = directory(0o2750);
    let journal = directory(0o700);
    let store = Store::open(data.path()).unwrap();
    let mut auth = Auth::new(Identity::open(identity.path()).unwrap(), store.handle()).unwrap();
    let key = SigningKey::from_bytes(&[111; 32]);
    let c = auth
        .bootstrap_challenge(key.verifying_key().to_bytes())
        .unwrap();
    auth.bootstrap_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap();
    let c = auth
        .login_challenge(key.verifying_key().to_bytes())
        .unwrap();
    let token = auth
        .login_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned();
    let uid = rustix::process::geteuid().as_raw();
    let gid = fs::metadata(input.path()).unwrap().gid();
    let runtime = Runtime::with_coordination(
        Directory::open(input.path(), uid, gid, 0o2750).unwrap(),
        Directory::open(output.path(), uid, gid, 0o2750).unwrap(),
        journal.path().into(),
        Arc::new(crate::coordination::Coordination::default()),
    )
    .unwrap();
    let a = Availability {
        format: 1,
        boot_id: boot().unwrap(),
        realm: auth.durable_realm().unwrap(),
        device_key_sha256: hash(&auth.public_key()),
        material_sha256: "d".repeat(64),
        sample_uptime_ms: now().unwrap(),
        tls_origin_ready: true,
        gate_ready: true,
        station_trial_supported: false,
        station_save_supported: false,
    };
    runtime.output.publish(Slot::Availability, &a).unwrap();
    Fixture {
        runtime,
        auth: Arc::new(Mutex::new(auth)),
        token,
        dirs: vec![data, identity, input, output, journal],
        _store: store,
    }
}
pub(super) fn hint(f: &Fixture) -> Hint {
    serde_json::from_slice(&f.runtime.input.read(Slot::Hint).unwrap().unwrap()).unwrap()
}
pub(super) fn root_status(f: &Fixture, state: State, mutate: impl FnOnce(&mut Status)) {
    let h = hint(f);
    let mut s = Status {
        format: 1,
        binding: h.binding,
        state,
        sequence: h.sequence,
        sample_uptime_ms: now().unwrap(),
        rollback_verified: state == State::Closed,
        guard_released: state == State::Closed,
        refusal: None,
    };
    mutate(&mut s);
    f.runtime.output.publish(Slot::Status, &s).unwrap();
}
#[tokio::test]
async fn real_owner_start_is_durable_single_use_and_waits_for_root_consumption_before_heartbeat() {
    let f = fixture();
    let calls = idle();
    let first = f
        .runtime
        .start(f.auth.clone(), f.token.clone(), "one".into(), &calls)
        .await
        .unwrap();
    let initial = hint(&f);
    assert!(!initial.open, "owner windows keep the encrypted AP");
    assert!(initial.action == Action::Start);
    assert_eq!(initial.sequence, 1);
    assert!(f.dirs[4].path().join("pending.json").is_file());
    let json = serde_json::to_string(&initial).unwrap();
    assert!(!json.contains(&f.token));
    assert!(!first.to_string().contains("nonce"));
    assert!(f
        .runtime
        .coordination
        .telephony(rustsimhub_domain::CallAction::Dial)
        .is_err());
    assert!(f
        .runtime
        .coordination
        .telephony(rustsimhub_domain::CallAction::Hangup)
        .unwrap()
        .is_none());
    let same = f
        .runtime
        .start(f.auth.clone(), f.token.clone(), "one".into(), &calls)
        .await
        .unwrap();
    assert_eq!(same["operation_id"], first["operation_id"]);
    assert_eq!(calls.checks.load(Ordering::SeqCst), 1);
    f.runtime.tick(f.auth.clone(), &calls).await.unwrap();
    assert!(hint(&f) == initial);
    root_status(&f, State::Starting, |_| {});
    f.runtime.tick(f.auth.clone(), &calls).await.unwrap();
    assert!(hint(&f).action == Action::KeepAlive);
    assert_eq!(hint(&f).sequence, 2);
    assert_eq!(
        hint(&f).binding.deadline_uptime_ms,
        initial.binding.deadline_uptime_ms
    );
    assert!(f
        .runtime
        .start(f.auth.clone(), f.token.clone(), "other".into(), &calls)
        .await
        .is_err());
    root_status(&f, State::Closed, |s| s.binding.nonce = "f".repeat(64));
    f.runtime.tick(f.auth.clone(), &calls).await.unwrap();
    assert!(f.runtime.coordination.network().is_err());
    root_status(&f, State::Closed, |_| {});
    f.runtime.tick(f.auth.clone(), &calls).await.unwrap();
    assert!(f.runtime.coordination.network().is_ok());
    assert!(!f.dirs[4].path().join("pending.json").exists());
    assert_eq!(
        f.runtime
            .status(f.auth.clone(), f.token.clone())
            .await
            .unwrap()["state"],
        "closed"
    );
}
#[tokio::test]
async fn delegated_or_missing_permissions_and_root_readiness_never_publish_a_start() {
    let f = fixture();
    let client = SigningKey::from_bytes(&[112; 32]);
    let token = {
        let mut a = f.auth.lock().unwrap();
        a.open_pairing(&f.token).unwrap();
        let scopes = [Scope::NetworkManage];
        let c = a
            .pairing_challenge(client.verifying_key().to_bytes(), Kind::Client, &scopes)
            .unwrap();
        let id = a
            .pairing_finish(&c.id, &client.sign(&c.transcript).to_bytes())
            .unwrap();
        a.approve(
            &f.token,
            &id,
            client.verifying_key().to_bytes(),
            Kind::Client,
            &scopes,
        )
        .unwrap();
        let c = a
            .login_challenge(client.verifying_key().to_bytes())
            .unwrap();
        a.login_finish(&c.id, &client.sign(&c.transcript).to_bytes())
            .unwrap()
            .expose()
            .to_owned()
    };
    assert!(f
        .runtime
        .operation_status(f.auth.clone(), token.clone(), "f".repeat(64))
        .await
        .is_err());
    assert!(f
        .runtime
        .start(f.auth.clone(), token, "no".into(), &idle())
        .await
        .is_err());
    assert!(f.runtime.input.read(Slot::Hint).unwrap().is_none());
    let mut a: Availability =
        serde_json::from_slice(&f.runtime.output.read(Slot::Availability).unwrap().unwrap())
            .unwrap();
    a.tls_origin_ready = false;
    f.runtime.output.publish(Slot::Availability, &a).unwrap();
    assert!(f
        .runtime
        .start(f.auth.clone(), f.token.clone(), "no-tls".into(), &idle())
        .await
        .is_err());
    assert!(!f.dirs[4].path().join("pending.json").exists());
    a.tls_origin_ready = true;
    f.runtime.output.publish(Slot::Availability, &a).unwrap();
    let busy = NoCalls {
        checks: AtomicUsize::new(0),
        fail: true,
    };
    assert!(f
        .runtime
        .start(f.auth.clone(), f.token.clone(), "busy".into(), &busy)
        .await
        .is_err());
    assert!(f.runtime.input.read(Slot::Hint).unwrap().is_none());
}
#[tokio::test]
async fn auth_instance_loss_sends_cancel_and_unknown_keeps_network_exclusion() {
    let f = fixture();
    f.runtime
        .start(f.auth.clone(), f.token.clone(), "loss".into(), &idle())
        .await
        .unwrap();
    root_status(&f, State::Ready, |_| {});
    *f.auth.lock().unwrap() =
        Auth::new(Identity::load(f.dirs[1].path()).unwrap(), f._store.handle()).unwrap();
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    assert!(hint(&f).action == Action::Cancel);
    assert!(f.runtime.coordination.network().is_err());
    root_status(&f, State::Unknown, |_| {});
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    assert!(f.runtime.coordination.network().is_err());
    root_status(&f, State::Closed, |_| {});
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    assert!(f.runtime.coordination.network().is_ok());
}
#[tokio::test]
async fn a_late_ready_receipt_cannot_resume_a_cancelled_lease() {
    let f = fixture();
    let first = f
        .runtime
        .start(f.auth.clone(), f.token.clone(), "cancel".into(), &idle())
        .await
        .unwrap();
    root_status(&f, State::Ready, |_| {});
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    f.runtime
        .cancel(
            f.auth.clone(),
            f.token.clone(),
            first["operation_id"].as_str().unwrap().into(),
        )
        .await
        .unwrap();
    let cancelled = hint(&f);
    assert!(cancelled.action == Action::Cancel);
    root_status(&f, State::Ready, |_| {});
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    assert!(hint(&f) == cancelled);
    assert_eq!(
        f.runtime
            .status(f.auth.clone(), f.token.clone())
            .await
            .unwrap()["state"],
        "closing"
    );
    assert!(f.runtime.coordination.network().is_err());
    root_status(&f, State::Closed, |_| {});
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    assert!(f.runtime.coordination.network().is_ok());
}
#[tokio::test]
async fn recovered_core_cancels_old_start_and_keeps_lock_until_exact_root_close() {
    let mut f = fixture();
    f.runtime
        .start(f.auth.clone(), f.token.clone(), "recovery".into(), &idle())
        .await
        .unwrap();
    let old = hint(&f);
    let input = f.runtime.input.clone();
    let output = f.runtime.output.clone();
    let journal = f.runtime.journal.clone();
    let coordination = f.runtime.coordination.clone();
    drop(f.runtime);
    f.runtime = Runtime::with_coordination(input, output, journal, coordination).unwrap();
    let current = hint(&f);
    assert!(current.action == Action::Cancel);
    assert!(current.binding == old.binding);
    assert!(f.runtime.coordination.network().is_err());
    let reused = f
        .runtime
        .start(f.auth.clone(), f.token.clone(), "recovery".into(), &idle())
        .await
        .unwrap();
    assert_eq!(reused["state"], "unknown");
    assert!(hint(&f).action == Action::Cancel);
    root_status(&f, State::Closed, |_| {});
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    assert!(f.runtime.coordination.network().is_ok());
}
/// What the next boot finds: the durable journal of the earlier one and empty runtime slots.
pub(super) fn reboot(f: Fixture) -> Fixture {
    let Fixture {
        runtime,
        auth,
        token,
        dirs,
        _store,
    } = f;
    let (input, output) = (runtime.input.clone(), runtime.output.clone());
    drop(runtime);
    for d in [&dirs[2], &dirs[3]] {
        for e in fs::read_dir(d.path()).unwrap() {
            fs::remove_file(e.unwrap().path()).unwrap();
        }
    }
    let (now, old) = (boot().unwrap(), "77777777-7777-4777-8777-777777777777");
    for e in fs::read_dir(dirs[4].path()).unwrap() {
        let p = e.unwrap().path();
        let text = fs::read_to_string(&p).unwrap();
        fs::write(&p, text.replace(&now, old)).unwrap();
    }
    let runtime = Runtime::with_coordination(
        input,
        output,
        dirs[4].path().into(),
        Arc::new(crate::coordination::Coordination::default()),
    )
    .unwrap();
    Fixture {
        runtime,
        auth,
        token,
        dirs,
        _store,
    }
}
/// Root's status for the session of the earlier boot; no hint exists to copy it from.
pub(super) fn earlier_status(f: &Fixture, state: State) {
    let binding = f
        .runtime
        .session
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .record
        .binding
        .clone();
    let closed = state == State::Closed;
    let s = Status {
        format: 1,
        binding,
        state,
        sequence: 1,
        sample_uptime_ms: now().unwrap(),
        rollback_verified: closed,
        guard_released: closed,
        refusal: None,
    };
    f.runtime.output.publish(Slot::Status, &s).unwrap();
}
#[tokio::test]
async fn power_loss_holds_the_network_only_until_root_proves_the_session_is_gone() {
    let f = fixture();
    let old = f
        .runtime
        .start(f.auth.clone(), f.token.clone(), "before".into(), &idle())
        .await
        .unwrap();
    let f = reboot(f);
    // Nothing of the earlier boot is replayed or cancelled into the new one.
    assert!(f.runtime.input.read(Slot::Hint).unwrap().is_none());
    earlier_status(&f, State::Unknown);
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    assert!(f.runtime.coordination.network().is_err());
    earlier_status(&f, State::Closed);
    f.runtime.tick(f.auth.clone(), &idle()).await.unwrap();
    assert!(f.runtime.coordination.network().is_ok());
    assert!(!f.dirs[4].path().join("pending.json").exists());
    let (realm, key) = {
        let auth = f.auth.lock().unwrap();
        (auth.durable_realm().unwrap(), hash(&auth.public_key()))
    };
    let a = Availability {
        format: 1,
        boot_id: boot().unwrap(),
        realm,
        device_key_sha256: key,
        material_sha256: "d".repeat(64),
        sample_uptime_ms: now().unwrap(),
        tls_origin_ready: true,
        gate_ready: true,
        station_trial_supported: false,
        station_save_supported: false,
    };
    f.runtime.output.publish(Slot::Availability, &a).unwrap();
    let next = f
        .runtime
        .start(f.auth.clone(), f.token.clone(), "after".into(), &idle())
        .await
        .unwrap();
    assert_ne!(next["operation_id"], old["operation_id"]);
}
