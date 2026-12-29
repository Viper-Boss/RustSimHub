// SPDX-License-Identifier: AGPL-3.0-only
//! Exercise the shipped candidate's event loop against an isolated dbus-daemon.
//! The Core end is an owned Unix stream. No radio or system bus is involved.
mod process;
use super::*;
use crate::core_channel::CoreRecoveryPort;
use crate::product_host::{run_epoch, serve};
use socket2::Socket;
use std::future::pending;
use std::io::Read;
use tokio::io::{unix::AsyncFd, AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::oneshot;
use zbus::zvariant::Value;

const OTHER: &str = "/org/bluez/hci0/dev_AB_BB_CC_DD_EE_FF";
const ORDER: [&str; 4] = ["app+", "adv+", "adv-", "app-"];

async fn objects(bluez: &Connection) {
    bluez
        .object_server()
        .at("/", zbus::fdo::ObjectManager)
        .await
        .unwrap();
}
fn options(device: &str) -> HashMap<String, OwnedValue> {
    HashMap::from([(
        "device".into(),
        Value::from(OwnedObjectPath::try_from(device).unwrap())
            .try_into()
            .unwrap(),
    )])
}
async fn info(bluez: &Connection, target: &str, device: &str) -> zbus::Result<Vec<u8>> {
    Proxy::new(
        bluez,
        target,
        Characteristic::DeviceInfo.path(),
        "org.bluez.GattCharacteristic1",
    )
    .await?
    .call("ReadValue", &(options(device),))
    .await
}
async fn bound(bluez: &Connection, target: &str, calls: &Calls) {
    bounded(async {
        loop {
            if calls.rows().contains(&"adv+") {
                if let Ok(value) = info(bluez, target, DEVICE).await {
                    assert_eq!(value, crate::manifest::DEVICE_INFO);
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
}
async fn write(bluez: &Connection, target: &str, device: &str, id: u8) -> zbus::Result<()> {
    let mut opts = options(device);
    opts.insert("type".into(), Value::from("request").try_into().unwrap());
    let (kind, ch) = if id <= 3 {
        (1, Characteristic::AuthExchange)
    } else {
        (2, Characteristic::Command)
    };
    let frame = vec![
        b'R', b'B', 1, kind, id, 0, 0, 0, 1, 0, 3, 0, b'a', b'b', b'c',
    ];
    Proxy::new(bluez, target, ch.path(), "org.bluez.GattCharacteristic1")
        .await?
        .call("WriteValue", &(frame, opts))
        .await
}
async fn subscribe(bluez: &Connection, target: &str, ch: Characteristic) -> AsyncFd<Socket> {
    let mut opts = options(DEVICE);
    opts.insert("mtu".into(), OwnedValue::from(23u16));
    let (fd, mtu): (zbus::zvariant::OwnedFd, u16) =
        Proxy::new(bluez, target, ch.path(), "org.bluez.GattCharacteristic1")
            .await
            .unwrap()
            .call("AcquireNotify", &(opts,))
            .await
            .unwrap();
    assert_eq!(mtu, 23);
    AsyncFd::new(Socket::from(std::os::fd::OwnedFd::from(fd))).unwrap()
}
async fn notification(fd: &AsyncFd<Socket>) -> Vec<u8> {
    let mut bytes = [0; 21];
    loop {
        let mut readable = fd.readable().await.unwrap();
        if let Ok(result) = readable.try_io(|socket| socket.get_ref().read(&mut bytes)) {
            return bytes[..result.unwrap()].to_vec();
        }
    }
}
fn channel() -> (CoreRecoveryPort, UnixStream) {
    let (client, server) = UnixStream::pair().unwrap();
    let uid = server.peer_cred().unwrap().uid();
    (CoreRecoveryPort::attach(client, uid).unwrap(), server)
}
async fn auth(core: &mut UnixStream) {
    let mut packet = [0; 9];
    core.read_exact(&mut packet).await.unwrap();
    assert_eq!(packet, [0, 0, 0, 5, 1, 1, b'a', b'b', b'c']);
}
async fn eof(core: &mut UnixStream) {
    let mut b = [0];
    let count = tokio::time::timeout(Duration::from_millis(750), core.read(&mut b))
        .await
        .expect("original Core descriptor still open")
        .unwrap();
    assert_eq!(count, 0, "unexpected duplicate Core I/O");
}

#[tokio::test]
async fn core_eof_ends_product_epoch_without_waiting_for_another_callback() {
    let (_bus, bluez, backend, host, calls) = setup().await;
    objects(&bluez).await;
    let target = backend.shared.connection.unique_name().unwrap().to_string();
    let (port, mut core) = channel();
    let driver = run_epoch(
        backend,
        host,
        port,
        bluez.unique_name().unwrap().as_str(),
        [71; 16],
        pending(),
    );
    let client = async {
        bound(&bluez, &target, &calls).await;
        write(&bluez, &target, DEVICE, 1).await.unwrap();
        auth(&mut core).await;
        drop(core);
    };
    let (result, ()) = bounded(async { tokio::join!(driver, client) }).await;
    assert!(result.is_err());
    assert_eq!(calls.rows(), ORDER);
}

#[tokio::test]
async fn stop_fences_pending_core_before_held_advertisement_withdrawal() {
    let (_bus, bluez, backend, host, calls) = setup().await;
    objects(&bluez).await;
    let target = backend.shared.connection.unique_name().unwrap().to_string();
    let (port, mut core) = channel();
    let (stop, stopped) = oneshot::channel();
    let driver = run_epoch(
        backend,
        host,
        port,
        bluez.unique_name().unwrap().as_str(),
        [72; 16],
        async { stopped.await.unwrap() },
    );
    let client = async {
        bound(&bluez, &target, &calls).await;
        write(&bluez, &target, DEVICE, 1).await.unwrap();
        auth(&mut core).await;
        calls.hold.store(true, Ordering::Release);
        stop.send(()).unwrap();
        while !calls.rows().contains(&"adv-") {
            calls.started.notified().await;
        }
        eof(&mut core).await;
        calls.hold.store(false, Ordering::Release);
        calls.release.notify_one();
    };
    let (result, ()) = bounded(async { tokio::join!(driver, client) }).await;
    result.unwrap();
    assert_eq!(calls.rows(), ORDER);
}

#[tokio::test]
async fn device_loss_retires_the_only_peer_and_never_forwards_a_second_device() {
    let (_bus, bluez, backend, host, calls) = setup().await;
    objects(&bluez).await;
    let target = backend.shared.connection.unique_name().unwrap().to_string();
    let (port, mut core) = channel();
    let driver = run_epoch(
        backend,
        host,
        port,
        bluez.unique_name().unwrap().as_str(),
        [73; 16],
        pending(),
    );
    let client = async {
        bound(&bluez, &target, &calls).await;
        bluez.object_server().at(OTHER, Device).await.unwrap();
        assert!(write(&bluez, &target, OTHER, 1).await.is_err());
        write(&bluez, &target, DEVICE, 1).await.unwrap();
        auth(&mut core).await;
        bluez
            .object_server()
            .remove::<Device, _>(DEVICE)
            .await
            .unwrap();
        eof(&mut core).await;
    };
    let (result, ()) = bounded(async { tokio::join!(driver, client) }).await;
    assert!(result.is_err());
    assert_eq!(calls.rows(), ORDER);
}

#[tokio::test]
async fn ambiguous_connected_devices_do_not_select_a_peer_or_open_core() {
    let (_bus, bluez, backend, host, calls) = setup().await;
    bluez.object_server().at(OTHER, Device).await.unwrap();
    objects(&bluez).await;
    let (port, mut core) = channel();
    let result = bounded(run_epoch(
        backend,
        host,
        port,
        bluez.unique_name().unwrap().as_str(),
        [74; 16],
        pending(),
    ))
    .await;
    assert!(result.is_err());
    assert_eq!(calls.rows(), ORDER);
    eof(&mut core).await;
}

#[tokio::test]
async fn manager_rejection_is_bounded_and_compensates_only_attempted_objects() {
    for (action, order) in [("app+", vec!["app+", "app-"]), ("adv+", ORDER.to_vec())] {
        let (_bus, bluez, backend, host, calls) = setup().await;
        objects(&bluez).await;
        *calls.fail_action.lock().unwrap() = Some(action);
        let (port, mut core) = channel();
        let result = bounded(run_epoch(
            backend,
            host,
            port,
            bluez.unique_name().unwrap().as_str(),
            [75; 16],
            pending(),
        ))
        .await;
        assert!(result.is_err());
        assert_eq!(calls.rows(), order);
        eof(&mut core).await;
    }
}

#[tokio::test]
async fn bluez_restart_requires_a_fresh_explicit_host_and_does_not_clean_the_replacement() {
    let (bus, bluez, backend, host, calls) = setup().await;
    objects(&bluez).await;
    let target = backend.shared.connection.unique_name().unwrap().to_string();
    let (port, mut core) = channel();
    let replacement = bus.connect().await;
    let fresh = Arc::new(Calls::default());
    serve_managers(&replacement, &fresh).await;
    let driver = run_epoch(
        backend,
        host,
        port,
        bluez.unique_name().unwrap().as_str(),
        [76; 16],
        pending(),
    );
    let restart = async {
        bound(&bluez, &target, &calls).await;
        write(&bluez, &target, DEVICE, 1).await.unwrap();
        auth(&mut core).await;
        bluez.release_name("org.bluez").await.unwrap();
        replacement.request_name("org.bluez").await.unwrap();
        eof(&mut core).await;
    };
    let (result, ()) = bounded(async { tokio::join!(driver, restart) }).await;
    assert!(result.is_err());
    assert_eq!(calls.rows(), ["app+", "adv+"]);
    assert!(fresh.rows().is_empty());
    assert!(info(&replacement, &target, DEVICE).await.is_err());

    let conn = bus.connect().await;
    let name = conn.unique_name().unwrap().to_string();
    assert_ne!(target, name);
    let (stop, stopped) = oneshot::channel();
    let second = serve(conn, 1001, [77; 16], async { stopped.await.unwrap() });
    let client = async {
        bound(&replacement, &name, &fresh).await;
        stop.send(()).unwrap();
    };
    let (result, ()) = bounded(async { tokio::join!(second, client) }).await;
    result.unwrap();
    assert_eq!(fresh.rows(), ORDER);
}

async fn serve_managers(bluez: &Connection, calls: &Arc<Calls>) {
    bluez
        .object_server()
        .at("/org/bluez/hci0", Gatt(calls.clone()))
        .await
        .unwrap();
    bluez
        .object_server()
        .at("/org/bluez/hci0", Advertising(calls.clone()))
        .await
        .unwrap();
    bluez.object_server().at(DEVICE, Device).await.unwrap();
    objects(bluez).await;
}

#[tokio::test]
async fn real_gatt_calls_and_two_notification_fds_route_consecutive_opaque_exchanges() {
    let (_bus, bluez, backend, host, calls) = setup().await;
    objects(&bluez).await;
    let target = backend.shared.connection.unique_name().unwrap().to_string();
    let (port, mut core) = channel();
    let (stop, stopped) = oneshot::channel();
    let driver = run_epoch(
        backend,
        host,
        port,
        bluez.unique_name().unwrap().as_str(),
        [78; 16],
        async { stopped.await.unwrap() },
    );
    let client = async {
        bound(&bluez, &target, &calls).await;
        let auth = subscribe(&bluez, &target, Characteristic::AuthExchange).await;
        let result = subscribe(&bluez, &target, Characteristic::Result).await;
        for id in 1..=5u8 {
            write(&bluez, &target, DEVICE, id).await.unwrap();
            let mut packet = [0; 9];
            core.read_exact(&mut packet).await.unwrap();
            let kind = if id <= 3 { 1 } else { 2 };
            assert_eq!(packet, [0, 0, 0, 5, 1, kind, b'a', b'b', b'c']);
            // Opaque relay only. This synthetic peer does not authenticate or grant anything.
            core.write_all(&[0, 0, 0, 3, 1, kind, id]).await.unwrap();
            let (fd, tag) = if id <= 3 { (&auth, 1) } else { (&result, 3) };
            let expected = [b'R', b'B', 1, tag, id, 0, 0, 0, 1, 0, 1, 0, id];
            assert_eq!(notification(fd).await, expected);
            if id >= 4 {
                let last: Vec<u8> = Proxy::new(
                    &bluez,
                    target.as_str(),
                    Characteristic::Result.path(),
                    "org.bluez.GattCharacteristic1",
                )
                .await
                .unwrap()
                .call("ReadValue", &(options(DEVICE),))
                .await
                .unwrap();
                assert_eq!(last, expected);
            }
        }
        stop.send(()).unwrap();
        eof(&mut core).await;
    };
    let (result, ()) = bounded(async { tokio::join!(driver, client) }).await;
    result.unwrap();
    assert_eq!(calls.rows(), ORDER);
}

#[tokio::test]
async fn stop_during_registration_owns_the_late_reply_and_removes_only_the_application() {
    let (_bus, bluez, backend, host, calls) = setup().await;
    calls.hold.store(true, Ordering::Release);
    let (port, mut core) = channel();
    let (stop, stopped) = oneshot::channel();
    let driver = run_epoch(
        backend,
        host,
        port,
        bluez.unique_name().unwrap().as_str(),
        [79; 16],
        async { stopped.await.unwrap() },
    );
    let client = async {
        calls.started.notified().await;
        stop.send(()).unwrap();
        tokio::task::yield_now().await;
        calls.hold.store(false, Ordering::Release);
        calls.release.notify_one();
    };
    let (result, ()) = bounded(async { tokio::join!(driver, client) }).await;
    result.unwrap();
    assert_eq!(calls.rows(), ["app+", "app-"]);
    eof(&mut core).await;
}

#[tokio::test]
async fn failed_withdrawal_never_reports_a_clean_shutdown() {
    for action in ["adv-", "app-"] {
        let (_bus, bluez, backend, host, calls) = setup().await;
        objects(&bluez).await;
        *calls.fail_action.lock().unwrap() = Some(action);
        let target = backend.shared.connection.unique_name().unwrap().to_string();
        let (port, mut core) = channel();
        let (stop, stopped) = oneshot::channel();
        let driver = run_epoch(
            backend,
            host,
            port,
            bluez.unique_name().unwrap().as_str(),
            [80; 16],
            async { stopped.await.unwrap() },
        );
        let client = async {
            bound(&bluez, &target, &calls).await;
            stop.send(()).unwrap();
            eof(&mut core).await;
        };
        let (result, ()) = bounded(async { tokio::join!(driver, client) }).await;
        assert_eq!(result, Err(Error::Unknown));
        assert_eq!(calls.rows(), ORDER);
    }
}

#[tokio::test]
async fn release_from_the_pinned_owner_never_triggers_a_second_withdrawal() {
    let (_bus, bluez, backend, host, calls) = setup().await;
    objects(&bluez).await;
    let target = backend.shared.connection.unique_name().unwrap().to_string();
    let (port, mut core) = channel();
    let driver = run_epoch(
        backend,
        host,
        port,
        bluez.unique_name().unwrap().as_str(),
        [81; 16],
        pending(),
    );
    let client = async {
        bound(&bluez, &target, &calls).await;
        write(&bluez, &target, DEVICE, 1).await.unwrap();
        auth(&mut core).await;
        let _: () = Proxy::new(
            &bluez,
            target.as_str(),
            crate::manifest::ADVERTISEMENT_PATH,
            "org.bluez.LEAdvertisement1",
        )
        .await
        .unwrap()
        .call("Release", &())
        .await
        .unwrap();
        eof(&mut core).await;
    };
    let (result, ()) = bounded(async { tokio::join!(driver, client) }).await;
    assert!(result.is_err());
    assert_eq!(calls.rows(), ["app+", "adv+", "app-"]);
}

#[tokio::test]
async fn missing_bluez_or_early_shutdown_does_not_publish_an_application() {
    let bus = Bus::new().await;
    assert_eq!(
        bounded(serve(bus.connect().await, 1001, [82; 16], pending())).await,
        Err(Error::Unavailable)
    );
    let bluez = bus.connect().await;
    let calls = Arc::new(Calls::default());
    serve_managers(&bluez, &calls).await;
    bluez.request_name("org.bluez").await.unwrap();
    bounded(serve(bus.connect().await, 1001, [83; 16], async {}))
        .await
        .unwrap();
    assert!(calls.rows().is_empty());
}

#[tokio::test]
async fn present_bluez_without_hci0_does_not_use_another_adapter() {
    let bus = Bus::new().await;
    let bluez = bus.connect().await;
    let calls = Arc::new(Calls::default());
    let objects = bluez.object_server();
    objects
        .at("/org/bluez/hci1", Gatt(calls.clone()))
        .await
        .unwrap();
    objects
        .at("/org/bluez/hci1", Advertising(calls.clone()))
        .await
        .unwrap();
    objects.at("/", zbus::fdo::ObjectManager).await.unwrap();
    bluez.request_name("org.bluez").await.unwrap();
    let result = bounded(serve(bus.connect().await, 1001, [84; 16], pending())).await;
    assert!(result.is_err());
    assert!(calls.rows().is_empty());
}

#[tokio::test]
async fn removing_switch_or_core_endpoint_closes_session_and_withdraws_in_order() {
    use std::{fs, os::unix::fs::PermissionsExt};
    for remove_marker in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("ble.enabled");
        let socket = dir.path().join("core.sock");
        fs::write(&marker, []).unwrap();
        fs::set_permissions(&marker, fs::Permissions::from_mode(0o600)).unwrap();
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o660)).unwrap();
        let uid = rustix::process::geteuid().as_raw();
        let gid = rustix::process::getegid().as_raw();
        let stop = crate::product_host::monitor(&marker, uid, &socket, uid, gid).unwrap();
        let (_bus, bluez, backend, host, calls) = setup().await;
        objects(&bluez).await;
        let target = backend.shared.connection.unique_name().unwrap().to_string();
        let (port, mut core) = channel();
        let driver = run_epoch(
            backend,
            host,
            port,
            bluez.unique_name().unwrap().as_str(),
            [85; 16],
            stop,
        );
        let client = async {
            bound(&bluez, &target, &calls).await;
            write(&bluez, &target, DEVICE, 1).await.unwrap();
            auth(&mut core).await;
            fs::remove_file(if remove_marker { &marker } else { &socket }).unwrap();
            eof(&mut core).await;
        };
        let (result, ()) = bounded(async { tokio::join!(driver, client) }).await;
        result.unwrap();
        assert_eq!(calls.rows(), ORDER);
    }
}
