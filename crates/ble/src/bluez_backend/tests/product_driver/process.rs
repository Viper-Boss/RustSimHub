// SPDX-License-Identifier: AGPL-3.0-only
//! Invoked only by firmware/system/ble/run_product_process.sh. The worker is
//! a separate, unmodified product executable, not an in-process run_epoch.
use super::*;
use rustix::process::{kill_process, Pid, Signal};
use std::{
    os::unix::process::ExitStatusExt,
    process::{Child, Command, Stdio},
};

const ADDRESS: &str = "unix:path=/run/dbus/system_bus_socket";

async fn manager() -> (Connection, Arc<Calls>) {
    let bus = zbus::connection::Builder::address(ADDRESS)
        .unwrap()
        .build()
        .await
        .unwrap();
    let calls = Arc::new(Calls::default());
    serve_managers(&bus, &calls).await;
    (bus, calls)
}

struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Worker {
    fn start() -> Self {
        Self(
            Command::new("/worker")
                .arg("--serve-fixed-candidate")
                .env_clear()
                .env("DBUS_SYSTEM_BUS_ADDRESS", ADDRESS)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        )
    }
    async fn registered(&mut self, calls: &Calls) -> String {
        bounded(async {
            loop {
                assert!(
                    self.0.try_wait().unwrap().is_none(),
                    "worker exited before registration"
                );
                if let Some(sender) = calls.registered_by.lock().unwrap().clone() {
                    return sender;
                }
                calls.started.notified().await;
            }
        })
        .await
    }
    async fn finished(&mut self, cause: Cause) {
        let status = bounded(async {
            loop {
                if let Some(status) = self.0.try_wait().unwrap() {
                    return status;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        let mut stdout = Vec::new();
        self.0
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut stdout)
            .unwrap();
        assert!(stdout.is_empty());
        let mut stderr = Vec::new();
        self.0
            .stderr
            .take()
            .unwrap()
            .read_to_end(&mut stderr)
            .unwrap();
        match cause {
            Cause::Term => assert!(status.success()),
            Cause::Crash => assert_eq!(status.signal(), Some(9)),
            Cause::OwnerLoss | Cause::OwnerCrash => {
                assert_eq!(status.code(), Some(1));
                assert!(stderr == b"explicit BLE recovery candidate stopped; cleanup may require inspection\n");
                return;
            }
        }
        assert!(stderr.is_empty());
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Cause {
    Term,
    Crash,
    OwnerLoss,
    OwnerCrash,
}

struct Retired {
    target: String,
    auth: AsyncFd<Socket>,
    result: AsyncFd<Socket>,
}
impl Retired {
    async fn check(&self, bluez: &Connection) {
        assert!(bounded(info(bluez, &self.target, DEVICE)).await.is_err());
        assert!(bounded(write(bluez, &self.target, DEVICE, 1))
            .await
            .is_err());
        for fd in [&self.auth, &self.result] {
            assert!(
                bounded(notification(fd)).await.is_empty(),
                "retired FD delivered data"
            );
        }
    }
}

#[tokio::test]
#[ignore = "requires private mount, network, PID and synthetic UIDs via run_product_process.sh"]
async fn installed_worker_retires_sources_on_exit_crash_and_owner_change() {
    assert_eq!(rustix::process::geteuid().as_raw(), 1002);
    assert!(std::path::Path::new("/.isolated-ble-process").is_file());
    let mut events = UnixStream::connect("/run/rustsimhub/recovery/events.sock")
        .await
        .unwrap();
    assert_eq!(events.peer_cred().unwrap().uid(), 1001);
    let (mut bluez, mut calls) = manager().await;
    bluez.request_name("org.bluez").await.unwrap();
    let mut retired: Vec<Retired> = Vec::new();
    let mut stale_owner = None;
    for (epoch, cause) in [
        Cause::Crash,
        Cause::OwnerLoss,
        Cause::OwnerCrash,
        Cause::Term,
    ]
    .into_iter()
    .enumerate()
    {
        let mut worker = Worker::start();
        let target = worker.registered(&calls).await;
        bound(&bluez, &target, &calls).await;
        if let Some(old) = stale_owner.take() {
            assert!(bounded(info(&old, &target, DEVICE)).await.is_err());
            assert!(bounded(write(&old, &target, DEVICE, 1)).await.is_err());
        }
        let auth = subscribe(&bluez, &target, Characteristic::AuthExchange).await;
        let result = subscribe(&bluez, &target, Characteristic::Result).await;
        for old in &retired {
            assert_ne!(old.target, target);
            old.check(&bluez).await;
        }
        for id in 1..=4 {
            bounded(write(&bluez, &target, DEVICE, id)).await.unwrap();
            let (fd, tag) = if id <= 3 { (&auth, 1) } else { (&result, 3) };
            let expected = [
                b'R',
                b'B',
                1,
                tag,
                id,
                0,
                0,
                0,
                1,
                0,
                1,
                0,
                16 * epoch as u8 + id,
            ];
            assert_eq!(bounded(notification(fd)).await, expected);
        }
        for old in &retired {
            old.check(&bluez).await;
        }
        // Wait until the independent Core fixture actually holds command 5.
        bounded(write(&bluez, &target, DEVICE, 5)).await.unwrap();
        assert_eq!(bounded(events.read_u8()).await.unwrap(), b'P');
        let (next, fresh) = manager().await;
        match cause {
            Cause::Crash => worker.0.kill().unwrap(),
            Cause::Term => {
                kill_process(Pid::from_raw(worker.0.id() as i32).unwrap(), Signal::TERM).unwrap();
            }
            Cause::OwnerLoss => {
                bluez.release_name("org.bluez").await.unwrap();
                stale_owner = Some(bluez.clone());
                next.request_name("org.bluez").await.unwrap();
            }
            Cause::OwnerCrash => {
                bluez.clone().close().await.unwrap();
                next.request_name("org.bluez").await.unwrap();
            }
        }
        worker.finished(cause).await;
        assert_eq!(bounded(events.read_u8()).await.unwrap(), b'E');
        if cause == Cause::Term {
            assert_eq!(calls.rows(), ORDER);
        } else {
            assert_eq!(calls.rows(), ["app+", "adv+"]);
        }
        assert!(fresh.rows().is_empty());
        if matches!(cause, Cause::OwnerLoss | Cause::OwnerCrash) {
            bluez = next;
            calls = fresh;
        } else {
            // A crashed worker can be explicitly started again under the
            // same BlueZ owner. Keep the actual manager and its bus name.
            calls.rows.lock().unwrap().clear();
            calls.registered_by.lock().unwrap().take();
        }
        let old = Retired {
            target,
            auth,
            result,
        };
        old.check(&bluez).await;
        retired.push(old);
    }
}
