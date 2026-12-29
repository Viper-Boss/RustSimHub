// SPDX-License-Identifier: AGPL-3.0-only
//! One explicit BlueZ epoch. Owns the actual lifecycle, callbacks and Core FD.
//! Owner replacement/disconnect never follows a new bus owner or reconnects.
mod activation;
use crate::{
    bluez_advertisement::ReleaseEvent,
    bluez_backend::{BluezBackend, BluezHost},
    bluez_control::{Adapter, BluezControl},
    bluez_gatt::{CallbackOperation, CallbackReply, CallbackRequest},
    core_channel::OnDemandCorePort,
    framing::WriteOptions,
    lifecycle::Connection,
    ports::{Epoch, Pending, SecurePortV1, State, DBUS_CALL_MS},
    transport::Transport,
    Error,
};
pub use activation::installed_stop;
#[cfg(test)]
pub(crate) use activation::monitor;
use std::{
    future::Future,
    task::Poll,
    time::{Duration, Instant},
};
fn now(start: Instant) -> u64 {
    start.elapsed().as_millis().min(u64::MAX as u128) as u64
}
async fn poll<S: SecurePortV1>(
    t: &mut Transport<BluezBackend, S>,
    at: u64,
) -> Result<State, Error> {
    futures_lite::future::poll_fn(|cx| Poll::Ready(t.poll(cx, at))).await
}
pub async fn serve(
    connection: zbus::Connection,
    core_uid: u32,
    domain: [u8; 16],
    stop: impl Future<Output = ()>,
) -> Result<(), Error> {
    tokio::pin!(stop);
    let bind = async {
        let dbus = zbus::fdo::DBusProxy::new(&connection)
            .await
            .map_err(|_| Error::Backend)?;
        let owner = dbus
            .get_name_owner(
                zbus::names::BusName::try_from("org.bluez").map_err(|_| Error::Backend)?,
            )
            .await
            .map_err(|_| Error::Unavailable)?
            .to_string();
        let control = BluezControl::bind(connection, &owner, Adapter::Hci0).await?;
        Ok::<_, Error>((control, owner))
    };
    let (control, owner) = tokio::select! {
        biased;
        _ = &mut stop => return Ok(()),
        result = tokio::time::timeout(Duration::from_millis(DBUS_CALL_MS), bind) =>
            result.map_err(|_| Error::Deadline)??,
    };
    let secure = OnDemandCorePort::new(core_uid)?;
    let (backend, host) = BluezBackend::new(control);
    run_epoch(backend, host, secure, &owner, domain, stop).await
}
pub async fn run_epoch<S: SecurePortV1>(
    backend: BluezBackend,
    mut host: BluezHost,
    secure: S,
    owner: &str,
    domain: [u8; 16],
    stop: impl Future<Output = ()>,
) -> Result<(), Error> {
    let start = Instant::now();
    let mut transport = Transport::new(backend, Some(secure), owner, domain)?;
    let epoch = transport.start(0)?;
    let lost = host.take_owner_loss()?;
    let mut link = None;
    enum Exit {
        Shutdown,
        OwnerLost,
        Released(ReleaseEvent),
        Failed(Error),
    }
    let exit = tokio::select! {
        biased;
        _ = stop => Exit::Shutdown,
        _ = lost => Exit::OwnerLost,
        result = active(&mut transport, &host, epoch, &mut link, start) => match result {
            Ok(event) => Exit::Released(event),
            Err(error) => Exit::Failed(error),
        },
    };

    // Revoke the original Core channel before awaiting a potentially stalled
    // BlueZ unregister. A failed secure operation may have done this already.
    if let Some(connection) = link {
        if transport.state() == State::Connected {
            let _ = transport.disconnected(&connection, now(start));
        }
    }
    let result = match exit {
        Exit::Shutdown => Ok(()),
        Exit::OwnerLost => {
            let _ = transport.owner_lost(owner, now(start));
            Err(Error::StaleContext)
        }
        Exit::Released(event) => {
            let _ = transport.advertisement_released(event.epoch(), event.owner(), now(start));
            Err(Error::Unavailable)
        }
        Exit::Failed(error) => Err(error),
    };
    transport.stop(now(start))?;
    // Keep polling owned registration futures for late compensation. Once
    // nothing can make further progress, an uncertain cleanup remains unknown.
    let drain = async {
        loop {
            poll(&mut transport, now(start)).await?;
            if transport.is_quiescent() {
                return Ok::<(), Error>(());
            }
            if !transport.has_pending_work() {
                return Err(Error::Unknown);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    if !matches!(
        tokio::time::timeout(Duration::from_secs(5), drain).await,
        Ok(Ok(()))
    ) {
        let _ = tokio::time::timeout(Duration::from_secs(1), host.close_connection()).await;
        return Err(Error::Unknown);
    }
    result
}

async fn active<S: SecurePortV1>(
    t: &mut Transport<BluezBackend, S>,
    host: &BluezHost,
    epoch: Epoch,
    link: &mut Option<Connection>,
    start: Instant,
) -> Result<ReleaseEvent, Error> {
    loop {
        match poll(t, now(start)).await? {
            State::Registering => tokio::time::sleep(Duration::from_millis(10)).await,
            State::Advertising => break,
            _ => return Err(t.last_error().unwrap_or(Error::Unknown)),
        }
    }
    let mut callbacks = host.take_callbacks(epoch)?;
    let mut released = host.take_release(epoch)?;
    let mut peer_lost: Pending<()> = Box::pin(std::future::pending());
    let mut tick = tokio::time::interval(Duration::from_millis(20));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_scan = None;
    loop {
        let step = async {
            // Poll on I/O wakeups as well as the deadline tick. Failure can
            // close a peer and leave the transport advertising in a single
            // poll. This one-epoch host must never reuse that dead channel.
            let request = std::future::poll_fn(|cx| {
                let state = t.poll(cx, now(start))?;
                if let Some(error) = t.last_error() {
                    return Poll::Ready(Err(error));
                }
                if !matches!(state, State::Advertising | State::Connected) {
                    return Poll::Ready(Err(Error::StaleContext));
                }
                if let Poll::Ready(req) = callbacks.poll_recv(cx) {
                    return Poll::Ready(req.map(Some).ok_or(Error::Unavailable));
                }
                tick.poll_tick(cx).map(|_| Ok(None))
            })
            .await?;
            if let Some(request) = request {
                let result = apply(t, link.as_ref(), &request, start).await;
                let error = result.as_ref().err().copied();
                request.finish(result);
                if let Some(error) = error {
                    return Err(error);
                }
            } else if last_scan.is_none_or(|at: Instant| at.elapsed() >= Duration::from_millis(250))
            {
                last_scan = Some(Instant::now());
                if link.is_some() {
                    host.check_peer(epoch).await?;
                } else {
                    return host.bind_connected_peer(epoch).await;
                }
            }
            Ok(None)
        };
        let peer = tokio::select! {
            biased;
            _ = &mut peer_lost => return Err(Error::StaleContext),
            event = &mut released => return event.map_err(|_| Error::Unavailable),
            result = step => result?,
        };
        if let Some(peer) = peer {
            *link = Some(t.connected(epoch, peer, now(start))?);
            peer_lost = host.wait_peer_lost(epoch);
        }
    }
}

async fn apply<S: SecurePortV1>(
    t: &mut Transport<BluezBackend, S>,
    link: Option<&Connection>,
    request: &CallbackRequest,
    start: Instant,
) -> Result<CallbackReply, Error> {
    let current = link.ok_or(Error::StaleContext)?;
    if current.epoch() != request.epoch() || current.peer() != request.peer() {
        return Err(Error::StaleContext);
    }
    request.check_current().await?;
    // A response packet can reach the peer just before its local
    // notification completion. Retain this one callback until drained.
    if t.has_pending_notifications() {
        tokio::time::timeout_at(
            request.deadline(),
            std::future::poll_fn(|cx| {
                let state = t.poll(cx, now(start))?;
                if state != State::Connected || t.last_error().is_some() {
                    Poll::Ready(Err(Error::StaleContext))
                } else if t.has_pending_notifications() {
                    Poll::Pending
                } else {
                    Poll::Ready(Ok(()))
                }
            }),
        )
        .await
        .map_err(|_| Error::Deadline)??;
        request.check_current().await?;
    }
    let reply = match request.operation() {
        // This host binds the single Device1 from the pinned object tree.
        CallbackOperation::BindPeer => return Err(Error::Protocol),
        CallbackOperation::Write { frame, .. } => {
            t.write(
                current,
                request.characteristic(),
                WriteOptions::REQUEST,
                now(start),
                frame.as_slice(),
            )?;
            CallbackReply::Accepted
        }
        CallbackOperation::ReadResult { .. } => CallbackReply::Value(t.read_result(current, 0)?),
    };
    request.check_current().await?;
    Ok(reply)
}
