// SPDX-License-Identifier: AGPL-3.0-only
use rustsimhub_auth::{Auth, Error, Result};
use rustsimhub_wire::AuthCommand;
use serde_json::Value;
use std::{sync::Mutex, time::Duration};

pub(crate) fn dispatch(auth: &Mutex<Auth>, command: AuthCommand) -> Result<Value> {
    let (token, change) = match command {
        AuthCommand::UsbShareStatus { token } => (token, None),
        AuthCommand::UsbShareSet {
            token,
            enabled,
            dns,
        } => (
            token,
            Some(format!("C {} {}\n", u8::from(enabled), dns.name())),
        ),
        _ => return Err(Error::InvalidInput),
    };
    let mut auth = auth.try_lock().map_err(|_| Error::Busy)?;
    if change.is_some() {
        auth.recent_owner(&token)?;
    } else {
        auth.owner_session(&token)?;
        // A read-only status query may take seconds. Do not block unrelated
        // session checks (including prepaid status) while waiting for IPC.
        drop(auth);
    }
    crate::bluetooth_mode::request_on(
        b"rustsimhub-usb-share-v1",
        change.as_deref().unwrap_or("S\n").as_bytes(),
        Duration::from_secs(17),
    )
}
