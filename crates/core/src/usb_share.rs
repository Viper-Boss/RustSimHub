// SPDX-License-Identifier: AGPL-3.0-only
use rustsimhub_auth::{Auth, Error, Result};
use rustsimhub_wire::{AuthCommand, UsbShareDns};
use serde_json::Value;
use std::{io::Write, os::unix::net::UnixStream, sync::Mutex, time::Duration};

pub(crate) fn dispatch(auth: &Mutex<Auth>, command: AuthCommand) -> Result<Value> {
    dispatch_with(auth, command, || {
        crate::bluetooth_mode::connect(b"rustsimhub-usb-share-v1", Duration::from_secs(17))
    })
}

pub(crate) fn dispatch_with(
    auth: &Mutex<Auth>,
    command: AuthCommand,
    connect: impl FnOnce() -> Result<UnixStream>,
) -> Result<Value> {
    let (token, change) = match command {
        AuthCommand::UsbShareStatus { token } => (token, None),
        AuthCommand::UsbShareSet {
            token,
            enabled,
            dns,
            expected,
        } => {
            let next = format!("{} {}", u8::from(enabled), dns.name());
            let message = match expected {
                Some(old) => format!(
                    "{} {} {} {next}\n",
                    if old.apply_unconfirmed { "P" } else { "U" },
                    u8::from(old.enabled),
                    old.dns.name()
                ),
                None if matches!(dns, UsbShareDns::Custom(_)) => return Err(Error::InvalidInput),
                None => format!("C {next}\n"),
            };
            (token, Some(message))
        }
        _ => return Err(Error::InvalidInput),
    };
    let authorize = |guard: &mut Auth| {
        if change.is_some() {
            guard.recent_owner(&token)
        } else {
            guard.owner_session(&token)
        }
    };
    let owner = authorize(&mut *auth.try_lock().map_err(|_| Error::Busy)?)?;
    let mut stream = connect()?;
    {
        // Commit only on the authenticated peer under the current authority.
        // DHCP restarts and reply timeouts must not stall the session mutex.
        let mut guard = auth.try_lock().map_err(|_| Error::Busy)?;
        if authorize(&mut guard)? != owner {
            return Err(Error::Forbidden);
        }
        stream
            .write_all(change.as_deref().unwrap_or("S\n").as_bytes())
            .map_err(|_| Error::Busy)?;
    }
    let state = crate::bluetooth_mode::read_reply(stream)?;
    if auth
        .try_lock()
        .map_err(|_| Error::Busy)?
        .owner_session(&token)?
        != owner
    {
        return Err(Error::Forbidden);
    }
    Ok(state)
}
