// SPDX-License-Identifier: AGPL-3.0-only
//! Real durable journal and protected slots of an earlier boot; the NM/nft proof is a fixture
//! here and exercised against a real D-Bus backend in nm/tests/restart.rs.
use super::*;
use crate::channel::{commit, rescan, station};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
};
use zeroize::Zeroizing;

const OLD_BOOT: &str = "20000000-0000-4000-8000-000000000009";
const COMMIT: &str = "20000000-0000-4000-8000-000000000004";
struct Proof(Result<bool>, Vec<Option<String>>);
impl Aftermath for Proof {
    async fn settled(&mut self, commit: Option<&str>, _profile: Option<[u8; 32]>) -> Result<bool> {
        self.1.push(commit.map(Into::into));
        self.0
    }
}
fn proof(v: Result<bool>) -> Proof {
    Proof(v, vec![])
}

/// Called by the opt-in NetworkManager test in three separate processes.
/// The preflight, earlier boot ID and absent AP guard are test inputs. The
/// authenticated operation ID, private journal and status writer are real.
pub(crate) async fn restart_profile_journal(
    phase: &str,
    nm: crate::nm::NetworkManager,
    ap: &Credentials,
    station: &crate::station_trial::StationCredentials,
) {
    struct PrivateManager<'a>(crate::nm::NetworkManager, &'a Credentials);
    impl Aftermath for PrivateManager<'_> {
        async fn settled(&mut self, id: Option<&str>, profile: Option<[u8; 32]>) -> Result<bool> {
            self.0.settled_after_restart(self.1, id, profile).await
        }
    }
    let path = std::path::Path::new("/var/commit-journal");
    if phase == "write" {
        fs::create_dir(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        let j = Journal::root(path).unwrap();
        let time = channel::uptime_ms().unwrap();
        let mut request = commit::tests::request();
        request.commit_id = station.uuid.clone();
        request.trial.binding.boot_id = OLD_BOOT.into();
        request.trial.binding.created_uptime_ms = time;
        request.trial.binding.deadline_uptime_ms = time + 120_000;
        request.trial.requested_uptime_ms = time;
        request.trial.deadline_uptime_ms = time + 40_000;
        request.trial.operation = station::Operation::Test {
            ssid: station.ssid.clone(),
            passphrase: station::Secret::new(station.passphrase.clone()),
        };
        request.requested_uptime_ms = time;
        request.deadline_uptime_ms = time + 40_000;
        j.consume(&request.trial.binding).unwrap();
        let trial = request.trial.intent().unwrap();
        j.consume_trial(&trial).unwrap();
        j.finish_trial(&station::Status {
            format: 1,
            intent: trial,
            phase: station::Phase::Ready,
            sample_uptime_ms: time,
            ap_https_verified: true,
            failure: None,
        })
        .unwrap();
        let intent = j
            .admit_commit(&request, &request.trial.binding, time)
            .unwrap();
        j.consume_commit(&request).unwrap();
        fs::write(
            "/run/original-operation",
            serde_json::to_vec(&intent).unwrap(),
        )
        .unwrap();
        assert!(j.commit_result(&intent).unwrap().is_none());
        return;
    }
    let mut intent: commit::Intent =
        serde_json::from_slice(&fs::read("/run/original-operation").unwrap()).unwrap();
    assert_eq!(intent.commit_id, station.uuid);
    let mut f = fixture(OLD_BOOT);
    f.worker.journal = Journal::root(path).unwrap();
    let mut proof = PrivateManager(nm, ap);
    if phase == "restart" {
        assert!(f.worker.journal.commit_result(&intent).unwrap().is_none());
        assert!(f.worker.settle_restart(&mut proof).await.unwrap());
        assert!(save(&f) == Some(commit::Phase::Saved));
    }
    assert!(!f.worker.settle_restart(&mut proof).await.unwrap());
    let result = f.worker.journal.commit_result(&intent).unwrap().unwrap();
    assert!(result.intent == intent && result.phase == commit::Phase::Saved);
    assert!(f.worker.journal.pending().unwrap().is_none());
    intent.trial.owner_generation += 1;
    assert!(f.worker.journal.commit_result(&intent).is_err());
}
struct Fixture {
    dirs: Vec<tempfile::TempDir>,
    worker: Worker,
    binding: Binding,
}
fn fixture(boot: &str) -> Fixture {
    let mut dirs = vec![];
    let mut open = |mode: u32| {
        let d = tempfile::tempdir().unwrap();
        fs::set_permissions(d.path(), fs::Permissions::from_mode(mode)).unwrap();
        let m = fs::metadata(d.path()).unwrap();
        let v = Directory::open(d.path(), m.uid(), m.gid(), mode).unwrap();
        dirs.push(d);
        v
    };
    // Uptimes of the earlier boot are unrelated to this one, normally far larger.
    let t = channel::uptime_ms().unwrap() + 9_000_000;
    let binding = Binding {
        request_id: "20000000-0000-4000-8000-000000000001".into(),
        boot_id: boot.into(),
        realm: "20000000-0000-4000-8000-000000000002".into(),
        device_key_sha256: "1".repeat(64),
        material_sha256: "2".repeat(64),
        core_instance: "3".repeat(64),
        nonce: "4".repeat(64),
        created_uptime_ms: t,
        deadline_uptime_ms: t + 240_000,
    };
    let worker = Worker {
        input: open(0o2750),
        output: open(0o2750),
        journal: Journal::open(open(0o700)).unwrap(),
        boot: channel::boot_id().unwrap(),
        realm: binding.realm.clone(),
        key: binding.device_key_sha256.clone(),
        material: binding.material_sha256.clone(),
    };
    worker.journal.consume(&binding).unwrap();
    Fixture {
        dirs,
        worker,
        binding,
    }
}
fn put<T: serde::Serialize>(f: &Fixture, name: String, value: &T) {
    let path = f.dirs[2].path().join(name);
    fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}
/// Exactly what consume_commit leaves behind when power fails during the save.
fn saving(f: &Fixture) -> commit::Intent {
    let t = f.binding.created_uptime_ms;
    let i = commit::Request {
        format: 1,
        trial: station::Request {
            format: 1,
            binding: f.binding.clone(),
            trial_id: "20000000-0000-4000-8000-000000000003".into(),
            owner_key_sha256: "5".repeat(64),
            owner_generation: 1,
            requested_uptime_ms: t,
            deadline_uptime_ms: t + 40_000,
            operation: station::Operation::Test {
                ssid: "synthetic station".into(),
                passphrase: station::Secret::new(Zeroizing::new("synthetic-passphrase".into())),
            },
        },
        commit_id: COMMIT.into(),
        requested_uptime_ms: t + 1000,
        deadline_uptime_ms: t + 41_000,
    }
    .intent()
    .unwrap();
    put(f, format!("{}.intent", i.key().unwrap()), &i);
    put(
        f,
        format!("{}.commit-active", f.binding.journal_key().unwrap()),
        &i,
    );
    i
}
fn scanning(f: &Fixture) -> rescan::Intent {
    let t = f.binding.created_uptime_ms;
    let i = rescan::Intent {
        format: 1,
        binding: f.binding.clone(),
        scan_id: "20000000-0000-4000-8000-000000000005".into(),
        owner_key_sha256: "5".repeat(64),
        owner_generation: 1,
        requested_uptime_ms: t,
        deadline_uptime_ms: t + 40_000,
        request_sha256: "6".repeat(64),
    };
    f.worker.journal.consume_rescan(&i).unwrap();
    i
}
fn parent(f: &Fixture) -> Option<State> {
    let raw = f.worker.output.read(Slot::Status).unwrap()?;
    Some(
        Status::parse(&raw, &f.binding, channel::uptime_ms().unwrap())
            .unwrap()
            .state,
    )
}
fn save(f: &Fixture) -> Option<commit::Phase> {
    let raw = f.worker.output.read(Slot::StationCommitStatus).unwrap()?;
    let s: commit::Status = serde_json::from_slice(&raw).unwrap();
    s.validate(channel::uptime_ms().unwrap(), &channel::boot_id().unwrap())
        .unwrap();
    Some(s.phase)
}
#[tokio::test]
async fn a_hotspot_interrupted_by_power_loss_closes_after_proof_and_frees_the_next_one() {
    let f = fixture(OLD_BOOT);
    let mut unproven = proof(Err(Error::Changed));
    assert!(f.worker.settle_restart(&mut unproven).await.is_err());
    assert!(f.worker.recover().unwrap());
    assert!(parent(&f) == Some(State::Unknown));
    assert!(f.worker.journal.pending().unwrap().is_some());

    let mut p = proof(Ok(false));
    assert!(f.worker.settle_restart(&mut p).await.unwrap());
    assert_eq!(p.1, [None]);
    assert!(parent(&f) == Some(State::Closed));
    assert!(f.worker.journal.pending().unwrap().is_none());
    assert!(!f.worker.recover().unwrap());
    // Nothing left to do, and the old request can still not be replayed.
    assert!(!f.worker.settle_restart(&mut p).await.unwrap());
    assert_eq!(p.1.len(), 1);
    assert!(f.worker.journal.consume(&f.binding).is_err());
    let mut next = f.binding.clone();
    next.boot_id = f.worker.boot.clone();
    next.request_id = "20000000-0000-4000-8000-000000000007".into();
    f.worker.journal.consume(&next).unwrap();
}
#[tokio::test]
async fn a_session_of_this_boot_is_never_settled_even_when_nothing_seems_left() {
    let f = fixture(&channel::boot_id().unwrap());
    let mut p = proof(Ok(false));
    assert!(!f.worker.settle_restart(&mut p).await.unwrap());
    assert!(p.1.is_empty());
    assert!(f.worker.recover().unwrap());
    assert!(f.worker.journal.pending().unwrap().is_some());
}
#[tokio::test]
async fn an_interrupted_scan_stays_unknown_but_does_not_hold_the_session() {
    let f = fixture(OLD_BOOT);
    let i = scanning(&f);
    assert!(f
        .worker
        .settle_restart(&mut proof(Ok(false)))
        .await
        .unwrap());
    assert!(parent(&f) == Some(State::Closed));
    let s = configuration::rescan::cached(&f.worker, &i)
        .unwrap()
        .unwrap();
    assert!(s.phase == rescan::Phase::Unknown);
}
#[tokio::test]
async fn an_interrupted_save_is_reported_as_saved_only_with_its_enabled_profile() {
    let f = fixture(OLD_BOOT);
    let i = saving(&f);
    // Before the proof the save is not declared Unknown for good.
    assert!(f.worker.recover().unwrap());
    assert!(save(&f).is_none());
    assert!(f.worker.journal.commit_result(&i).unwrap().is_none());
    let mut p = proof(Ok(true));
    assert!(f.worker.settle_restart(&mut p).await.unwrap());
    assert_eq!(p.1, [Some(COMMIT.to_owned())]);
    assert!(save(&f) == Some(commit::Phase::Saved));
    assert!(f.worker.journal.committed(&f.binding).unwrap().is_some());
    assert!(f.worker.journal.pending().unwrap().is_none());
    // A saved handoff has its own proof; no Closed receipt is invented for it.
    assert!(f.worker.journal.closed(&f.binding).unwrap().is_none());
    assert!(parent(&f) != Some(State::Closed));
}
#[tokio::test]
async fn an_unfinished_save_stays_unknown_and_still_frees_the_radio() {
    for handed_out in [false, true] {
        let f = fixture(OLD_BOOT);
        let i = saving(&f);
        if handed_out {
            // Unknown was already told before the power went: a later find cannot rewrite it.
            let s = configuration::commit::status(i.clone(), commit::Phase::Unknown).unwrap();
            put(&f, format!("{}.result", i.key().unwrap()), &s);
        }
        let mut p = proof(Ok(handed_out));
        assert!(f.worker.settle_restart(&mut p).await.unwrap());
        assert!(save(&f) == Some(commit::Phase::Unknown));
        assert!(f
            .worker
            .journal
            .commit_pending(&f.binding)
            .unwrap()
            .is_none());
        assert!(f.worker.journal.pending().unwrap().is_none());
        assert!(parent(&f) == Some(State::Closed));
        assert!(!f.worker.recover().unwrap());
    }
}
