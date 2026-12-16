// SPDX-License-Identifier: AGPL-3.0-only
use super::*;

const FILE: &str = "mobile-data.json";
const CONFIRMATION_DELAY: Duration = Duration::from_secs(3);
const CONFIRMATION_LIFETIME: Duration = Duration::from_secs(15);
static CONFIRMATION: Mutex<Option<Confirmation>> = Mutex::new(None);

struct Confirmation {
    session: [u8; 32],
    code: String,
    version: String,
    prepared: Instant,
}

fn consume_confirmation(
    pending: &mut Option<Confirmation>,
    token: &str,
    version: &str,
    enabled: bool,
    code: Option<&str>,
    now: Instant,
) -> Result<()> {
    if enabled {
        let session: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        if !pending.as_ref().is_some_and(|proof| {
            let age = now.saturating_duration_since(proof.prepared);
            age >= CONFIRMATION_DELAY
                && age < CONFIRMATION_LIFETIME
                && proof.session == session
                && Some(proof.code.as_str()) == code
                && proof.version == version
        }) {
            return Err(Error::Forbidden);
        }
    } else if code.is_some() {
        return Err(Error::InvalidInput);
    }
    *pending = None;
    Ok(())
}

pub(super) fn unavailable() -> Value {
    json!({"available":false,"reason":"设备网络服务暂未提供蜂窝数据开关"})
}

fn observed(state: &Value, expected: &str) -> Result<bool> {
    let mobile = &state["mobile_data"];
    let version = mobile["version"]
        .as_str()
        .filter(|value| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or(Error::InvalidInput)?;
    if mobile["available"] != true || version != expected {
        return Err(Error::InvalidInput);
    }
    mobile["enabled"].as_bool().ok_or(Error::InvalidInput)
}

fn outstanding(previous: &Value, status: &Value, now: u64) -> Result<bool> {
    if previous["boot_id"] != status["boot_id"] {
        return Ok(false);
    }
    let expires = previous["expires_uptime_ms"]
        .as_u64()
        .ok_or(Error::InvalidInput)?;
    let id = previous["request_id"].as_str().ok_or(Error::InvalidInput)?;
    let receipt = &status["mobile_data"];
    let terminal = matches!(
        receipt["state"].as_str(),
        Some("applied" | "rejected" | "unknown")
    );
    Ok(expires > now && !(terminal && receipt["request_id"] == id))
}

pub(super) fn prepare(token: &str, version: String) -> Result<Value> {
    if observed(&snapshot()?, &version)? {
        return Err(Error::InvalidInput);
    }
    let code = random_hex()?;
    *CONFIRMATION.try_lock().map_err(|_| Error::Busy)? = Some(Confirmation {
        session: Sha256::digest(token.as_bytes()).into(),
        code: code.clone(),
        version,
        prepared: Instant::now(),
    });
    Ok(json!({"confirmation":code}))
}

pub(super) fn set(token: &str, enabled: bool, version: &str, code: Option<&str>) -> Result<Value> {
    let _writer = WRITER.try_lock().map_err(|_| Error::Busy)?;
    let state = snapshot()?;
    if observed(&state, version)? && enabled {
        return Err(Error::InvalidInput);
    }
    let now = uptime_ms()?;
    let path = Path::new(INPUT).join(FILE);
    // Preserve the one live mailbox request until the agent has acknowledged it.
    match fs::symlink_metadata(&path) {
        Ok(_) => {
            let previous = read_status(&path, rustix::process::geteuid().as_raw(), 0o640)?;
            if outstanding(&previous, &state, now)? {
                return Err(Error::Busy);
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(Error::Io),
    }
    let mut pending = CONFIRMATION.try_lock().map_err(|_| Error::Busy)?;
    consume_confirmation(&mut pending, token, version, enabled, code, Instant::now())?;
    let id = random_request_id()?;
    let value = json!({
        "request_id":id, "boot_id":state["boot_id"], "expires_uptime_ms":now + 15000,
        "version":version, "enabled":enabled
    });
    write_input(FILE, &id, &value)?;
    Ok(json!({"request_id":id,"state":"pending"}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_confirmation_waits_is_session_and_version_bound_and_is_consumed() {
        let start = Instant::now();
        let create = || {
            Some(Confirmation {
                session: Sha256::digest(b"owner").into(),
                code: "proof".into(),
                version: "version".into(),
                prepared: start,
            })
        };
        let mut pending = create();
        let early = start + Duration::from_millis(2999);
        let ready = start + CONFIRMATION_DELAY;
        let expired = start + CONFIRMATION_LIFETIME;
        for (session, version, code, time) in [
            ("owner", "version", Some("proof"), early),
            ("another", "version", Some("proof"), ready),
            ("owner", "new-version", Some("proof"), ready),
            ("owner", "version", None, ready),
            ("owner", "version", Some("wrong"), ready),
            ("owner", "version", Some("proof"), expired),
        ] {
            assert_eq!(
                consume_confirmation(&mut pending, session, version, true, code, time),
                Err(Error::Forbidden),
            );
            assert!(pending.is_some());
        }
        assert_eq!(
            consume_confirmation(&mut pending, "owner", "version", true, Some("proof"), ready),
            Ok(())
        );
        assert_eq!(
            consume_confirmation(&mut pending, "owner", "version", true, Some("proof"), ready),
            Err(Error::Forbidden)
        );
        let mut pending = create();
        assert_eq!(
            consume_confirmation(&mut pending, "owner", "version", false, None, start),
            Ok(())
        );
        assert!(pending.is_none());
    }

    #[test]
    fn mobile_data_requires_a_current_verified_observation() {
        let version = "a".repeat(64);
        let state = json!({"mobile_data":{"available":true,"enabled":false,"version":version}});
        assert_eq!(observed(&state, &version), Ok(false));
        assert_eq!(observed(&state, &"b".repeat(64)), Err(Error::InvalidInput));
        for (field, invalid) in [
            ("version", json!("A".repeat(64))),
            ("enabled", json!(null)),
            ("available", json!(false)),
        ] {
            let mut state = state.clone();
            state["mobile_data"][field] = invalid;
            assert_eq!(observed(&state, &version), Err(Error::InvalidInput));
        }
        assert_eq!(observed(&json!({}), &version), Err(Error::InvalidInput));
    }

    #[test]
    fn awaiting_receipt_preserves_live_mailbox_even_when_observed_version_changes() {
        let previous = json!({"boot_id":"boot","request_id":"one","version":"old",
            "expires_uptime_ms":15000,"enabled":true});
        let mut status = json!({"boot_id":"boot","mobile_data":{"version":"new"}});
        assert_eq!(outstanding(&previous, &status, 14999), Ok(true));
        assert_eq!(outstanding(&previous, &status, 15000), Ok(false));
        status["mobile_data"]["request_id"] = json!("two");
        status["mobile_data"]["state"] = json!("applied");
        assert_eq!(outstanding(&previous, &status, 14999), Ok(true));
        status["mobile_data"]["request_id"] = json!("one");
        for terminal in ["applied", "rejected", "unknown"] {
            status["mobile_data"]["state"] = json!(terminal);
            assert_eq!(outstanding(&previous, &status, 14999), Ok(false));
        }
        status["boot_id"] = json!("another-boot");
        status["mobile_data"] = json!({});
        assert_eq!(outstanding(&previous, &status, 14999), Ok(false));
    }
}
