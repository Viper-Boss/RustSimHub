// SPDX-License-Identifier: AGPL-3.0-only
//! Cross-layer setup-AP flow tests using real Auth, LocalSetup, protected slots, and journal.
//! Root radio/NM observations are explicit protocol fixtures; no real Wi-Fi interface is touched.
use super::*;
use ed25519_dalek::{Signer, SigningKey};
use rustsimhub_auth::{Identity, LocalSetup};
use rustsimhub_setup_ap::channel::{
    commit as wire_commit, rescan as wire_rescan, station as wire_trial,
};
use rustsimhub_storage::Store;
use std::os::unix::fs::PermissionsExt;
use zeroize::Zeroizing;

const SCAN_1: &str = "44444444-4444-4444-8444-444444444444";
const SCAN_2: &str = "55555555-5555-4555-8555-555555555555";
const SCAN_3: &str = "66666666-6666-4666-8666-666666666666";
const TRIAL_BAD: &str = "22222222-2222-4222-8222-222222222222";
const TRIAL_OK: &str = "22222222-2222-4222-8222-222222222223";
const COMMIT_1: &str = "33333333-3333-4333-8333-333333333333";
const SSID: &str = "SYNTHETIC_E2E_SSID";
const BAD_PASS: &str = "synthetic-wrong-pass";
const GOOD_PASS: &str = "synthetic-good-pass";

struct Quiet;
impl Idle for Quiet {
    async fn check(&self, _: &str) -> Result<()> {
        Ok(())
    }
    async fn device(&self, _: Arc<Mutex<LocalSetup>>) -> Result<()> {
        Ok(())
    }
}

fn dir(mode: u32) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(mode)).unwrap();
    d
}

struct Env {
    runtime: Runtime,
    auth: Arc<Mutex<Auth>>,
    gate: Arc<Mutex<LocalSetup>>,
    dirs: Vec<tempfile::TempDir>,
    _store: Store,
}

fn fresh_env() -> Env {
    let data = dir(0o700);
    let identity = dir(0o700);
    let setup = dir(0o700);
    let input = dir(0o2750);
    let output = dir(0o2750);
    let journal = dir(0o700);
    let store = Store::open(data.path()).unwrap();
    let auth = Auth::new(Identity::open(identity.path()).unwrap(), store.handle()).unwrap();
    LocalSetup::prepare_device_code(setup.path(), &auth).unwrap();
    let gate = LocalSetup::for_device(setup.path(), &auth)
        .unwrap()
        .unwrap();
    let uid = rustix::process::geteuid().as_raw();
    let gid = fs::metadata(input.path()).unwrap().gid();
    let runtime = Runtime::with_coordination(
        Directory::open(input.path(), uid, gid, 0o2750).unwrap(),
        Directory::open(output.path(), uid, gid, 0o2750).unwrap(),
        journal.path().into(),
        Arc::new(crate::coordination::Coordination::default()),
    )
    .unwrap();
    let avail = Availability {
        format: 1,
        boot_id: boot().unwrap(),
        realm: auth.durable_realm().unwrap(),
        device_key_sha256: hash(&auth.public_key()),
        material_sha256: "d".repeat(64),
        sample_uptime_ms: now().unwrap(),
        tls_origin_ready: true,
        gate_ready: true,
        station_trial_supported: true,
        station_save_supported: true,
    };
    runtime.output.publish(Slot::Availability, &avail).unwrap();
    Env {
        runtime,
        auth: Arc::new(Mutex::new(auth)),
        gate: Arc::new(Mutex::new(gate)),
        dirs: vec![data, identity, setup, input, output, journal],
        _store: store,
    }
}

fn reload(env: Env) -> Env {
    let input = env.runtime.input.clone();
    let output = env.runtime.output.clone();
    let journal = env.runtime.journal.clone();
    let coordination = env.runtime.coordination.clone();
    drop(env.runtime);
    let runtime = Runtime::with_coordination(input, output, journal, coordination).unwrap();
    Env {
        runtime,
        auth: env.auth,
        gate: env.gate,
        dirs: env.dirs,
        _store: env._store,
    }
}

fn read_hint(env: &Env) -> Hint {
    serde_json::from_slice(&env.runtime.input.read(Slot::Hint).unwrap().unwrap()).unwrap()
}

fn publish_parent(env: &Env, state: State) {
    let h = read_hint(env);
    let s = Status {
        format: 1,
        binding: h.binding,
        state,
        sequence: h.sequence,
        sample_uptime_ms: now().unwrap(),
        rollback_verified: state == State::Closed,
        guard_released: state == State::Closed,
        refusal: None,
    };
    env.runtime.output.publish(Slot::Status, &s).unwrap();
}

fn publish_scan_cap(
    env: &Env,
    remaining: usize,
    available: bool,
    refusal: Option<wire_rescan::Refusal>,
) {
    let c = wire_rescan::Capability {
        format: 1,
        binding: read_hint(env).binding,
        sample_uptime_ms: now().unwrap(),
        available,
        max_per_parent: wire_rescan::MAX_PER_PARENT,
        cooldown_ms: wire_rescan::COOLDOWN_MS,
        remaining,
        refusal,
        retry_after_uptime_ms: (refusal == Some(wire_rescan::Refusal::Cooldown))
            .then(|| now().unwrap() + wire_rescan::COOLDOWN_MS),
    };
    env.runtime
        .output
        .publish(Slot::RescanCapability, &c)
        .unwrap();
}

fn publish_scan_result(env: &Env, phase: wire_rescan::Phase, ap_verified: bool) {
    let raw = env
        .runtime
        .input
        .read(Slot::RescanRequest)
        .unwrap()
        .unwrap();
    let req: wire_rescan::Request = serde_json::from_slice(&raw).unwrap();
    let t = now().unwrap();
    let snapshot =
        (phase == wire_rescan::Phase::Ready).then_some(rustsimhub_setup_ap::nm::scan::Snapshot {
            requested_uptime_ms: t,
            completed_uptime_ms: t,
            last_scan_uptime_ms: t,
            networks: vec![],
            omitted: 0,
            truncated: false,
        });
    let s = wire_rescan::Status {
        format: 1,
        intent: req.intent().unwrap(),
        phase,
        sample_boot_id: boot().unwrap(),
        sample_uptime_ms: t,
        finished_uptime_ms: (phase != wire_rescan::Phase::Scanning).then_some(t),
        ap_https_verified: ap_verified,
        snapshot,
        refusal: (phase == wire_rescan::Phase::Refused).then_some(wire_rescan::Refusal::Conflict),
    };
    env.runtime.output.publish(Slot::RescanStatus, &s).unwrap();
}

fn claim_owner(env: &Env) -> (SigningKey, String) {
    let code = rustsimhub_auth::read_private(&env.dirs[2].path().join("setup.code"), 32)
        .unwrap()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let key = SigningKey::from_bytes(&[121; 32]);
    let mut a = env.auth.lock().unwrap();
    let mut g = env.gate.lock().unwrap();
    let c = g
        .begin(&mut a, &code, key.verifying_key().to_bytes())
        .unwrap();
    g.finish(&mut a, &code, &c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap();
    let c = a.login_challenge(key.verifying_key().to_bytes()).unwrap();
    let token = a
        .login_finish(&c.id, &key.sign(&c.transcript).to_bytes())
        .unwrap()
        .expose()
        .to_owned();
    (key, token)
}

fn assert_journal_has_no_secrets(env: &Env, secrets: &[&str]) {
    for entry in fs::read_dir(&env.runtime.journal).unwrap() {
        let text = fs::read_to_string(entry.unwrap().path()).unwrap();
        for secret in secrets {
            assert!(!text.contains(secret), "secret leaked into setup journal");
        }
    }
}

#[tokio::test]
async fn first_time_setup_adoption_rescan_cooldown_wrong_password_and_save() {
    let env = fresh_env();
    // Open first-setup round starts once and waits for Root Ready.
    env.runtime
        .bootstrap
        .tick(env.auth.clone(), Some(env.gate.clone()), &Quiet)
        .await
        .unwrap();
    let initial = read_hint(&env);
    assert!(initial.open);
    publish_parent(&env, State::Ready);
    env.runtime
        .bootstrap
        .tick(env.auth.clone(), Some(env.gate.clone()), &Quiet)
        .await
        .unwrap();

    // Claim Owner and adopt the existing open round without replacing the parent binding.
    let (_owner_key, token) = claim_owner(&env);
    env.runtime
        .start(env.auth.clone(), token.clone(), "adopt-e2e".into(), &Quiet)
        .await
        .unwrap();
    let op = initial.binding.request_id.clone();
    assert!(read_hint(&env).binding == initial.binding);

    // Single AP rescan, duplicate scan_id idempotency, then 30s cooldown refusal.
    publish_scan_cap(&env, 8, true, None);
    let begun = env
        .runtime
        .rescan_begin(
            env.auth.clone(),
            token.clone(),
            op.clone(),
            SCAN_1.into(),
            &Quiet,
        )
        .await
        .unwrap();
    assert_eq!(begun["state"], "submitting");
    let dup = env
        .runtime
        .rescan_begin(
            env.auth.clone(),
            token.clone(),
            op.clone(),
            SCAN_1.into(),
            &Quiet,
        )
        .await
        .unwrap();
    assert_eq!(dup["scan_id"], SCAN_1);
    publish_scan_result(&env, wire_rescan::Phase::Ready, true);
    let done = env
        .runtime
        .rescan_status(env.auth.clone(), token.clone(), op.clone(), SCAN_1.into())
        .await
        .unwrap();
    assert_eq!(done["state"], "ready");
    assert_eq!(done["historical"], false);
    assert_eq!(done["ap_return_verified"], true);

    publish_scan_cap(&env, 7, false, Some(wire_rescan::Refusal::Cooldown));
    assert!(env
        .runtime
        .rescan_begin(
            env.auth.clone(),
            token.clone(),
            op.clone(),
            SCAN_2.into(),
            &Quiet
        )
        .await
        .is_err());
    assert!(rescan::pending(&env.runtime.journal).unwrap().is_none());

    // Wrong-password trial returns Failed; valid retry returns Ready; explicit confirm saves.
    env.runtime
        .station_begin(
            env.auth.clone(),
            token.clone(),
            op.clone(),
            TRIAL_BAD.into(),
            SSID.into(),
            Zeroizing::new(BAD_PASS.into()),
            &Quiet,
        )
        .await
        .unwrap();
    let bad_req = wire_trial::Request::parse(
        &env.runtime
            .input
            .read(Slot::StationRequest)
            .unwrap()
            .unwrap(),
        &initial.binding,
        now().unwrap(),
    )
    .unwrap();
    env.runtime
        .output
        .publish(
            Slot::StationStatus,
            &wire_trial::Status {
                format: 1,
                intent: bad_req.intent().unwrap(),
                phase: wire_trial::Phase::Failed,
                sample_uptime_ms: now().unwrap(),
                ap_https_verified: true,
                failure: None,
            },
        )
        .unwrap();
    let bad_view = env
        .runtime
        .station_status(
            env.auth.clone(),
            token.clone(),
            op.clone(),
            TRIAL_BAD.into(),
        )
        .await
        .unwrap();
    assert_eq!(bad_view["state"], "failed");
    assert_eq!(bad_view["ap_return_verified"], true);

    env.runtime
        .station_begin(
            env.auth.clone(),
            token.clone(),
            op.clone(),
            TRIAL_OK.into(),
            SSID.into(),
            Zeroizing::new(GOOD_PASS.into()),
            &Quiet,
        )
        .await
        .unwrap();
    let ok_req = wire_trial::Request::parse(
        &env.runtime
            .input
            .read(Slot::StationRequest)
            .unwrap()
            .unwrap(),
        &initial.binding,
        now().unwrap(),
    )
    .unwrap();
    env.runtime
        .output
        .publish(
            Slot::StationStatus,
            &wire_trial::Status {
                format: 1,
                intent: ok_req.intent().unwrap(),
                phase: wire_trial::Phase::Ready,
                sample_uptime_ms: now().unwrap(),
                ap_https_verified: true,
                failure: None,
            },
        )
        .unwrap();
    assert_eq!(
        env.runtime
            .station_status(env.auth.clone(), token.clone(), op.clone(), TRIAL_OK.into())
            .await
            .unwrap()["state"],
        "ready"
    );

    env.runtime
        .commit_begin(
            env.auth.clone(),
            token.clone(),
            op.clone(),
            TRIAL_OK.into(),
            COMMIT_1.into(),
            SSID.into(),
            Zeroizing::new(GOOD_PASS.into()),
            &Quiet,
        )
        .await
        .unwrap();
    let commit_req = wire_commit::Request::parse(
        &env.runtime
            .input
            .read(Slot::StationCommitRequest)
            .unwrap()
            .unwrap(),
        &initial.binding,
        now().unwrap(),
    )
    .unwrap();
    let t = now().unwrap();
    env.runtime
        .output
        .publish(
            Slot::StationCommitStatus,
            &wire_commit::Status {
                format: 1,
                intent: commit_req.intent().unwrap(),
                phase: wire_commit::Phase::Saved,
                execution_uptime_ms: t,
                observation_boot_id: boot().unwrap(),
                sample_uptime_ms: t,
                settings_saved: true,
                ap_removed: true,
                checkpoints_cleared: true,
                guard_released: true,
                ap_https_verified: false,
                failure: None,
            },
        )
        .unwrap();
    let saved = env
        .runtime
        .commit_status(env.auth.clone(), token.clone(), op, COMMIT_1.into())
        .await
        .unwrap();
    assert_eq!(saved["state"], "saved");
    assert_eq!(saved["settings_saved"], true);
    assert!(env.runtime.coordination.network().is_ok());
    assert_journal_has_no_secrets(&env, &[SSID, BAD_PASS, GOOD_PASS, &token]);
}

#[tokio::test]
async fn already_claimed_device_owner_scan_failure_and_power_loss_recovery() {
    let env = fresh_env();
    // A challenge does not grant ownership. The durable claim must refuse a second owner.
    let (_owner_key, token) = claim_owner(&env);
    let intruder = SigningKey::from_bytes(&[122; 32]);
    {
        let mut auth = env.auth.lock().unwrap();
        let challenge = auth
            .bootstrap_challenge(intruder.verifying_key().to_bytes())
            .unwrap();
        assert!(auth
            .bootstrap_finish(
                &challenge.id,
                &intruder.sign(&challenge.transcript).to_bytes(),
            )
            .is_err());
        assert!(auth.recent_network_owner(&token).is_ok());
    }

    // Owner opens encrypted AP, runs a failing scan, verifies clean restoration.
    env.runtime
        .start(env.auth.clone(), token.clone(), "owner-e2e".into(), &Quiet)
        .await
        .unwrap();
    let op = read_hint(&env).binding.request_id;
    publish_parent(&env, State::Ready);
    env.runtime.tick(env.auth.clone(), &Quiet).await.unwrap();
    publish_scan_cap(&env, 8, true, None);
    env.runtime
        .rescan_begin(
            env.auth.clone(),
            token.clone(),
            op.clone(),
            SCAN_1.into(),
            &Quiet,
        )
        .await
        .unwrap();
    publish_scan_result(&env, wire_rescan::Phase::Failed, true);
    let failed = env
        .runtime
        .rescan_status(env.auth.clone(), token.clone(), op.clone(), SCAN_1.into())
        .await
        .unwrap();
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["ap_return_verified"], true);
    assert!(rescan::pending(&env.runtime.journal).unwrap().is_none());

    // Second scan interrupted by simulated restart/power loss keeps Unknown & network lock.
    publish_scan_cap(&env, 7, true, None);
    env.runtime
        .rescan_begin(
            env.auth.clone(),
            token.clone(),
            op.clone(),
            SCAN_2.into(),
            &Quiet,
        )
        .await
        .unwrap();
    let env = reload(env);
    assert!(read_hint(&env).action == Action::Cancel);
    assert!(env.runtime.coordination.network().is_err());
    let pending_view = env
        .runtime
        .rescan_status(env.auth.clone(), token.clone(), op.clone(), SCAN_2.into())
        .await
        .unwrap();
    assert_eq!(pending_view["authoritative_result"], false);
    assert!(rescan::pending(&env.runtime.journal).unwrap().is_some());

    // An unknown scan ID never proves non-execution.
    let absent = env
        .runtime
        .rescan_status(env.auth.clone(), token, op, SCAN_3.into())
        .await
        .unwrap();
    assert_eq!(absent["known"], false);
    assert_eq!(absent["not_found_is_not_proof"], true);
}

#[tokio::test]
async fn permission_isolation_blocks_delegated_client_and_bad_tokens() {
    let env = fresh_env();
    let (_owner_key, owner_token) = claim_owner(&env);
    let client_key = SigningKey::from_bytes(&[123; 32]);
    let client_token = {
        let mut a = env.auth.lock().unwrap();
        a.open_pairing(&owner_token).unwrap();
        let scopes = [Scope::NetworkManage];
        let c = a
            .pairing_challenge(client_key.verifying_key().to_bytes(), Kind::Client, &scopes)
            .unwrap();
        let pair = a
            .pairing_finish(&c.id, &client_key.sign(&c.transcript).to_bytes())
            .unwrap();
        a.approve(
            &owner_token,
            &pair,
            client_key.verifying_key().to_bytes(),
            Kind::Client,
            &scopes,
        )
        .unwrap();
        let c = a
            .login_challenge(client_key.verifying_key().to_bytes())
            .unwrap();
        a.login_finish(&c.id, &client_key.sign(&c.transcript).to_bytes())
            .unwrap()
            .expose()
            .to_owned()
    };

    env.runtime
        .start(env.auth.clone(), owner_token, "perm-e2e".into(), &Quiet)
        .await
        .unwrap();
    let op = read_hint(&env).binding.request_id;
    publish_parent(&env, State::Ready);

    for bad in [client_token, "0".repeat(64)] {
        assert!(env
            .runtime
            .start(env.auth.clone(), bad.clone(), "denied-start".into(), &Quiet)
            .await
            .is_err());
        assert!(env
            .runtime
            .rescan_begin(
                env.auth.clone(),
                bad.clone(),
                op.clone(),
                SCAN_1.into(),
                &Quiet
            )
            .await
            .is_err());
        assert!(env
            .runtime
            .rescan_status(env.auth.clone(), bad.clone(), op.clone(), SCAN_1.into())
            .await
            .is_err());
        assert!(env
            .runtime
            .rescan_cancel(env.auth.clone(), bad.clone(), op.clone(), SCAN_1.into())
            .await
            .is_err());
        assert!(env
            .runtime
            .station_begin(
                env.auth.clone(),
                bad.clone(),
                op.clone(),
                TRIAL_OK.into(),
                SSID.into(),
                Zeroizing::new(GOOD_PASS.into()),
                &Quiet,
            )
            .await
            .is_err());
        assert!(env
            .runtime
            .commit_begin(
                env.auth.clone(),
                bad,
                op.clone(),
                TRIAL_OK.into(),
                COMMIT_1.into(),
                SSID.into(),
                Zeroizing::new(GOOD_PASS.into()),
                &Quiet,
            )
            .await
            .is_err());
    }
    assert!(rescan::pending(&env.runtime.journal).unwrap().is_none());
}
