// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

#[tokio::test]
async fn invalid_first_read_cannot_claim_the_only_peer_or_reach_the_host() {
    let bus = Bus::new().await;
    let bluez = bus.bluez(Arc::new(Calls::default()), true).await;
    let (control, name) = setup(&bus, &bluez).await;
    let (export, mut requests) = GattExport::publish_with_peer_requests(&control, epoch(1))
        .await
        .unwrap();
    for (kind, offset) in [
        (Characteristic::DeviceInfo, u16::MAX),
        (Characteristic::Result, 1u16),
    ] {
        let mut opts = options(false);
        opts.insert("offset".into(), OwnedValue::from(offset));
        let response = bounded(async {
            tokio::select! {
                _ = requests.recv() => panic!("invalid offset entered peer binding"),
                response = read(&bluez, &name, kind, opts) => response,
            }
        })
        .await;
        assert!(response.is_err());
        assert!(requests.try_recv().is_err());
    }
    // A later valid caller must still be able to bind and complete.
    let call = writing(&bluez, &name);
    let bind = bounded(requests.recv()).await.unwrap();
    assert!(matches!(bind.operation(), CallbackOperation::BindPeer));
    export
        .bind_peer(PeerLease::bind(&control, epoch(1), DEVICE).await.unwrap())
        .await
        .unwrap();
    bind.finish(Ok(CallbackReply::Accepted));
    let next = bounded(requests.recv()).await.unwrap();
    assert!(matches!(next.operation(), CallbackOperation::Write { .. }));
    next.finish(Ok(CallbackReply::Accepted));
    bounded(call).await.unwrap().unwrap();
}

#[cfg(feature = "bluez-notify-fd")]
#[tokio::test]
async fn invalid_notify_source_cannot_claim_the_first_peer() {
    use zbus::zvariant::OwnedFd;
    let bus = Bus::new().await;
    let bluez = bus.bluez(Arc::new(Calls::default()), true).await;
    let (control, name) = setup(&bus, &bluez).await;
    let (_export, mut requests) = GattExport::publish_with_peer_requests(&control, epoch(1))
        .await
        .unwrap();
    let proxy = Proxy::new(
        &bluez,
        name.as_str(),
        Characteristic::AuthExchange.path(),
        "org.bluez.GattCharacteristic1",
    )
    .await
    .unwrap();
    let mut opts = options(false);
    opts.insert(
        "device".into(),
        object_value("/org/bluez/hci1/dev_11_22_33_44_55_66"),
    );
    opts.insert("mtu".into(), OwnedValue::from(23u16));
    let body = (opts,);
    let result: zbus::Result<(OwnedFd, u16)> = bounded(async {
        tokio::select! {
            _ = requests.recv() => panic!("invalid notification path entered peer binding"),
            result = proxy.call("AcquireNotify", &body) => result,
        }
    })
    .await;
    assert!(result.is_err());
    assert!(requests.try_recv().is_err());
}

#[tokio::test]
async fn contention_during_binding_and_write_preserves_the_winning_peer() {
    let bus = Bus::new().await;
    let bluez = bus.bluez(Arc::new(Calls::default()), true).await;
    let (control, name) = setup(&bus, &bluez).await;
    let (export, mut requests) = GattExport::publish_with_peer_requests(&control, epoch(1))
        .await
        .unwrap();
    let call = writing(&bluez, &name);
    let bind = bounded(requests.recv()).await.unwrap();
    assert!(matches!(bind.operation(), CallbackOperation::BindPeer));
    let contend = || async {
        let mut peers = Vec::new();
        for i in 0..16 {
            let (bluez, name) = (bluez.clone(), name.clone());
            peers.push(tokio::spawn(async move {
                let mut opts = options(true);
                opts.insert(
                    "device".into(),
                    object_value(&format!("/org/bluez/hci0/dev_11_22_33_44_55_{i:02X}")),
                );
                write(&bluez, &name, Characteristic::AuthExchange, frame(), opts).await
            }));
        }
        for task in peers {
            assert!(task.await.unwrap().is_err());
        }
    };
    bounded(contend()).await;
    assert!(requests.try_recv().is_err());
    bind.check_current().await.unwrap();
    export
        .bind_peer(PeerLease::bind(&control, epoch(1), DEVICE).await.unwrap())
        .await
        .unwrap();
    bind.finish(Ok(CallbackReply::Accepted));
    let next = bounded(requests.recv()).await.unwrap();
    assert_eq!(next.peer().device_path(), DEVICE);
    bounded(contend()).await;
    assert!(requests.try_recv().is_err());
    next.check_current().await.unwrap();
    next.finish(Ok(CallbackReply::Accepted));
    bounded(call).await.unwrap().unwrap();
    assert_eq!(
        export.publication.ingress.available_permits(),
        Characteristic::ALL.len()
    );
}

#[cfg(feature = "bluez-notify-fd")]
#[tokio::test]
async fn stalled_device_snapshot_holds_ingress_budget_until_completion() {
    use crate::bluez_peer::tests::{hold_snapshot, wait_held_snapshot};
    let bus = Bus::new().await;
    let bluez = bus.bluez(Arc::new(Calls::default()), true).await;
    let (control, name) = setup(&bus, &bluez).await;
    let (export, mut requests) = publish(&control, epoch(1)).await.unwrap();
    let ingress = &export.publication.ingress;
    // Reserve all but one admission so even a slow property read must account
    // for its full lifetime, before the host slot has been acquired.
    let held = ingress
        .try_acquire_many(Characteristic::ALL.len() as u32 - 1)
        .unwrap();
    hold_snapshot(&bluez, true).await;
    let call = writing(&bluez, &name);
    wait_held_snapshot(&bluez).await;
    assert_eq!(ingress.available_permits(), 0);
    assert!(bounded(read(
        &bluez,
        &name,
        Characteristic::DeviceInfo,
        options(false)
    ))
    .await
    .is_err());
    assert!(bounded(writing(&bluez, &name)).await.unwrap().is_err());
    assert!(requests.try_recv().is_err());
    hold_snapshot(&bluez, false).await;
    let request = bounded(requests.recv()).await.unwrap();
    request.finish(Ok(CallbackReply::Accepted));
    bounded(call).await.unwrap().unwrap();
    drop(held);
    assert_eq!(ingress.available_permits(), Characteristic::ALL.len());
    assert_eq!(
        bounded(read(
            &bluez,
            &name,
            Characteristic::DeviceInfo,
            options(false)
        ))
        .await
        .unwrap(),
        manifest::DEVICE_INFO
    );
}
