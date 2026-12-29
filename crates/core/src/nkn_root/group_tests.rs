// SPDX-License-Identifier: AGPL-3.0-only
//! Real Core ports and supervisor. Only the private Root peer is a fixture.
//! It owns every child it signals. Optional cgroup mode needs a fresh delegated
//! transient user service and never addresses the installation's service.
use super::*;
use ed25519_dalek::{Signer, SigningKey};
use rustix::process::{kill_process_group, test_kill_process_group, Pid, Signal};
use rustsimhub_nkn_agent::{Owner, Phase, Supervisor, SystemClock};
use std::{
    fs,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::PathBuf,
    process::{Child, Command},
};

struct Worker(Child);
impl Worker {
    fn new(group: i32) -> Self {
        Self(
            Command::new("/bin/sleep")
                .arg("30")
                .process_group(group)
                .spawn()
                .unwrap(),
        )
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn delegated_group() -> Option<PathBuf> {
    std::env::var_os("RSH_NKN_TEST_DELEGATED")?;
    let membership = fs::read_to_string("/proc/self/cgroup").unwrap();
    let path = membership.trim().strip_prefix("0::/user.slice/").unwrap();
    let parent = PathBuf::from("/sys/fs/cgroup/user.slice").join(path);
    let unit = parent.file_name().unwrap().to_str().unwrap();
    assert!(unit.starts_with("run-") && unit.ends_with(".service"));
    let group = parent.join(format!("nkn-test-{}", std::process::id()));
    fs::create_dir(&group).unwrap();
    Some(group)
}

fn root_peer(mut peer: UnixStream) {
    peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut leader = Worker::new(0);
    let id = leader.0.id();
    let group = Pid::from_raw(i32::try_from(id).unwrap()).unwrap();
    let mut second = Worker::new(group.as_raw_nonzero().get());
    let mut unrelated = Worker::new(0);
    let delegated = delegated_group();
    if let Some(path) = &delegated {
        for child in [&leader, &second] {
            fs::write(path.join("cgroup.procs"), child.0.id().to_string()).unwrap();
        }
        assert!(fs::read_to_string(path.join("cgroup.events"))
            .unwrap()
            .contains("populated 1"));
    }

    // A single scope, a single stop and a single release. The missing proof
    // may only be reconciled by reading the same registration.
    for (op, root, engine) in [
        (1, 1, 3),
        (2, 1, 2),
        (3, 1, 2),
        (3, 1, 2),
        (4, 1, 3),
        (5, 3, 3),
        (3, 2, 3),
    ] {
        let mut request = [0u8; 82];
        peer.read_exact(&mut request).unwrap();
        assert_eq!(&request[..5], b"RSCN\x01");
        assert_eq!(request[5], op);
        assert_eq!(
            &request[6..10],
            &(if op == 1 { 0u32 } else { 7 }).to_be_bytes()
        );
        if op == 4 {
            leader.0.kill().unwrap();
            leader.0.wait().unwrap();
        }
        if op == 5 {
            assert!(second.0.try_wait().unwrap().is_none());
            test_kill_process_group(group).unwrap();
        }
        if root == 2 {
            if let Some(path) = &delegated {
                fs::write(path.join("cgroup.kill"), "1").unwrap();
            } else {
                kill_process_group(group, Signal::KILL).unwrap();
            }
            assert!(!second.0.wait().unwrap().success());
            assert_eq!(test_kill_process_group(group), Err(rustix::io::Errno::SRCH));
            if let Some(path) = &delegated {
                assert!(fs::read_to_string(path.join("cgroup.procs"))
                    .unwrap()
                    .is_empty());
                assert!(fs::read_to_string(path.join("cgroup.events"))
                    .unwrap()
                    .lines()
                    .any(|line| line == "populated 0"));
                fs::remove_dir(path).unwrap();
                assert!(!path.exists());
            }
        }
        assert!(unrelated.0.try_wait().unwrap().is_none());
        let mut reply = [0u8; 87];
        reply[..5].copy_from_slice(b"RSHS\x01");
        reply[5..9].copy_from_slice(&7u32.to_be_bytes());
        reply[9..81].copy_from_slice(&request[10..82]);
        if op != 1 {
            reply[81..85].copy_from_slice(&id.to_be_bytes());
        }
        reply[85] = root;
        reply[86] = engine;
        peer.write_all(&reply).unwrap();
    }
}

#[test]
fn leader_exit_does_not_release_the_shared_process_group() {
    let state = tempfile::tempdir().unwrap();
    let identity = tempfile::tempdir().unwrap();
    for dir in [state.path(), identity.path()] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let store = rustsimhub_storage::Store::open(state.path()).unwrap();
    let mut auth = Auth::open(identity.path(), store.handle()).unwrap();
    let key = SigningKey::from_bytes(&[71; 32]);
    let challenge = auth
        .bootstrap_challenge(key.verifying_key().to_bytes())
        .unwrap();
    auth.bootstrap_finish(&challenge.id, &key.sign(&challenge.transcript).to_bytes())
        .unwrap();
    let login = auth
        .login_challenge(key.verifying_key().to_bytes())
        .unwrap();
    let token = auth
        .login_finish(&login.id, &key.sign(&login.transcript).to_bytes())
        .unwrap();
    let token = token.expose();
    let authority = auth.nkn_root_authority(token).unwrap();
    let auth = Arc::new(Mutex::new(auth));
    let (root, engine, policy, proof) = scoped_ports(
        auth.clone(),
        authority,
        PolicyDetails {
            hash: [2; 32],
            status: false,
            usage: false,
            #[cfg(feature = "usage-root-transport-candidate")]
            transactions: None,
        },
    )
    .unwrap();
    let (ours, peer) = UnixStream::pair().unwrap();
    proof.0.connection.lock().unwrap().stream = Some(ours);
    let worker = std::thread::spawn(move || root_peer(peer));
    let mut supervisor = Supervisor::new(root, engine, SystemClock).unwrap();
    let manual = supervisor.acquire(Owner::ManualEngine).unwrap();
    let source = Arc::new(proof.source());
    let cancel = supervisor.arm().unwrap();
    supervisor.begin(cancel, policy, proof).unwrap();
    let controller = Controller::new(auth);
    *controller.run.lock().unwrap() = Some(Run {
        supervisor,
        source,
        references: [Some(manual), None, None],
        remote: None,
        #[cfg(feature = "usage-root-transport-candidate")]
        statistics_epoch: 0,
        #[cfg(feature = "usage-root-transport-candidate")]
        statistics_query: false,
        #[cfg(feature = "usage-root-transport-candidate")]
        check_in: None,
    });
    assert_eq!(controller.drive().unwrap().unwrap().phase, Phase::Ready);
    assert!(controller.source().is_err());
    assert_eq!(
        controller.enable(token, Owner::Remote).unwrap().references,
        2
    );
    assert_eq!(
        controller
            .enable(token, Owner::Statistics)
            .unwrap()
            .references,
        3
    );
    assert!(controller.source().is_ok());
    assert_eq!(
        controller.disable(token, Owner::Remote).unwrap().references,
        2
    );
    assert!(controller.source().is_err());
    assert_eq!(
        controller
            .disable(token, Owner::ManualEngine)
            .unwrap()
            .phase,
        Phase::Ready
    );
    assert_eq!(
        controller.disable(token, Owner::Statistics).unwrap().phase,
        Phase::Stopping
    );
    assert_eq!(controller.drive().unwrap().unwrap().phase, Phase::Unknown);
    assert!(
        !controller
            .read_status(token)
            .unwrap()
            .original_process_exit_verified
    );
    assert!(controller.enable(token, Owner::Remote).is_err());
    assert_eq!(controller.drive().unwrap().unwrap().phase, Phase::Disabled);
    assert!(
        controller
            .read_status(token)
            .unwrap()
            .original_process_exit_verified
    );
    worker.join().unwrap();
}
