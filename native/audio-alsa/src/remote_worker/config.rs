// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use serde::Deserialize;
use std::{net::SocketAddr, time::SystemTime};
use tokio_rustls::rustls::{pki_types::CertificateDer, RootCertStore};
/// Protocol 2: one fixed login with an absolute boot-time end, for a single trial.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Dated {
    protocol: u16,
    relay_handle: String,
    address: SocketAddr,
    hostname: String,
    ca_der: Vec<u8>,
    username: String,
    password: String,
    // Absolute CLOCK_BOOTTIME, not a renewable TTL supplied by an Edge request.
    until_ms: u64,
}
/// Protocol 3: stays installed. The secret is shared with the relay only; each
/// session and each browser gets its own login, which ends within the hour.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lasting {
    protocol: u16,
    relay_handle: String,
    address: SocketAddr,
    hostname: String,
    ca_der: Vec<u8>,
    secret: String,
}
const LASTING: u16 = 3;
const LOGIN_SECONDS: u64 = 3600;
/// 2026-01-01. Before Wi-Fi time arrives the clock is far off, and a login dated
/// by it would be refused, or outlive its hour.
const CLOCK_FLOOR: u64 = 1_767_225_600;

/// One login of a relay using shared-secret access: "expiry:label", and the
/// base64 HMAC-SHA1 of that name, as the relay itself computes it.
fn login(secret: &str, now: SystemTime) -> Result<(String, String)> {
    use base64::Engine;
    use hmac::Mac;
    let now = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| Failure::Unavailable)?
        .as_secs();
    if now < CLOCK_FLOOR {
        return Err(Failure::Unavailable);
    }
    let username = format!("{}:rsh", now + LOGIN_SECONDS);
    let mut mac = hmac::Hmac::<sha1::Sha1>::new_from_slice(secret.as_bytes())
        .map_err(|_| Failure::Unavailable)?;
    mac.update(username.as_bytes());
    let password = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());
    Ok((username, password))
}
type Register = Arc<dyn Fn(&str) -> Result<crate::remote::Registration> + Send + Sync>;
type Grant = Arc<dyn Fn(&str) -> Result<wire::Access> + Send + Sync>;
pub(super) struct Registry {
    pub register: Register,
    /// Access for the browser's side. A dated login is never handed out.
    pub grant: Grant,
}
impl Registry {
    pub fn without_grant(register: Register) -> Self {
        Self {
            register,
            grant: Arc::new(|_| Err(Failure::Denied)),
        }
    }
}
fn roots(ca_der: Vec<u8>) -> Result<RootCertStore> {
    if ca_der.is_empty() || ca_der.len() > 8192 {
        return Err(Failure::BadRequest);
    }
    let mut roots = RootCertStore::empty();
    roots
        .add(CertificateDer::from(ca_der))
        .map_err(|_| Failure::Denied)?;
    Ok(roots)
}
pub(super) fn installed(bytes: &[u8]) -> Result<Registry> {
    if bytes.len() > wire::MAX_FRAME
        || bytes.iter().copied().find(|c| !c.is_ascii_whitespace()) != Some(b'{')
    {
        return Err(Failure::BadRequest);
    }
    #[derive(Deserialize)]
    struct Version {
        protocol: u16,
    }
    let version: Version = serde_json::from_slice(bytes).map_err(|_| Failure::BadRequest)?;
    match version.protocol {
        wire::PROTOCOL => dated(bytes),
        LASTING => lasting(bytes),
        _ => Err(Failure::BadRequest),
    }
}
fn lasting(bytes: &[u8]) -> Result<Registry> {
    let config: Lasting = serde_json::from_slice(bytes).map_err(|_| Failure::BadRequest)?;
    if config.protocol != LASTING
        || config.relay_handle != wire::RELAY
        || !wire::host(&config.hostname)
        || !(32..=256).contains(&config.secret.len())
        || !config.secret.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(Failure::BadRequest);
    }
    let roots = roots(config.ca_der)?;
    let (address, hostname, secret) = (config.address, config.hostname, config.secret);
    let register = {
        let hostname = hostname.clone();
        move |username: String, password: String| {
            crate::remote::Registration::from_installed(
                address,
                &hostname,
                roots.clone(),
                username,
                password,
                // Ends before the relay would refuse to extend it.
                Instant::now() + Duration::from_secs(LOGIN_SECONDS - 60),
            )
            .map_err(|_| Failure::Denied)
        }
    };
    // Validate immediately, before creating any control socket. No DNS or network I/O.
    crate::remote::Registration::validate_endpoint(address, &hostname)
        .map_err(|_| Failure::Denied)?;
    let shared = secret.clone();
    Ok(Registry {
        register: Arc::new(move |handle| {
            if handle != wire::RELAY {
                return Err(Failure::Denied);
            }
            let (username, password) = login(&shared, SystemTime::now())?;
            register(username, password)
        }),
        grant: Arc::new(move |handle| {
            if handle != wire::RELAY {
                return Err(Failure::Denied);
            }
            let (username, credential) = login(&secret, SystemTime::now())?;
            Ok(wire::Access {
                host: hostname.clone(),
                port: address.port(),
                username,
                credential,
                expires_in_seconds: LOGIN_SECONDS as u32,
            })
        }),
    })
}
fn dated(bytes: &[u8]) -> Result<Registry> {
    let config: Dated = serde_json::from_slice(bytes).map_err(|_| Failure::BadRequest)?;
    if config.protocol != wire::PROTOCOL || !wire::relay_handle(&config.relay_handle) {
        return Err(Failure::BadRequest);
    }
    let now = local::now_ms();
    let remaining = config
        .until_ms
        .checked_sub(now)
        .filter(|v| (1..=3_600_000).contains(v))
        .ok_or(Failure::Denied)?;
    let until = Instant::now() + Duration::from_millis(remaining);
    let roots = roots(config.ca_der)?;
    // Validate immediately, before creating any control socket. No DNS or network I/O.
    crate::remote::Registration::from_installed(
        config.address,
        &config.hostname,
        roots.clone(),
        config.username.clone(),
        config.password.clone(),
        until,
    )
    .map_err(|_| Failure::Denied)?;
    Ok(Registry::without_grant(Arc::new(move |handle| {
        if handle != config.relay_handle || local::now_ms() >= config.until_ms {
            return Err(Failure::Denied);
        }
        crate::remote::Registration::from_installed(
            config.address,
            &config.hostname,
            roots.clone(),
            config.username.clone(),
            config.password.clone(),
            until,
        )
        .map_err(|_| Failure::Denied)
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
    }
    #[test]
    fn a_login_matches_the_relay_formula_and_needs_a_plausible_clock() {
        // openssl dgst -sha1 -hmac 0123456789abcdef0123456789abcdef -binary | base64
        let (name, password) =
            login("0123456789abcdef0123456789abcdef", at(1_800_000_000)).unwrap();
        assert_eq!(name, "1800003600:rsh");
        assert_eq!(password, "kr+N3BNbUljUlpI1hxqRftA8UhQ=");
        assert!(login("0123456789abcdef0123456789abcdef", at(CLOCK_FLOOR - 1)).is_err());
        assert!(login("0123456789abcdef0123456789abcdef", at(0)).is_err());
    }
    #[test]
    fn a_lasting_registration_is_strict_and_only_it_grants_access() {
        let base = serde_json::json!({"protocol":3,"relay_handle":"primary","address":"9.9.9.9:5349",
            "hostname":"relay.example.org","ca_der":[1,2,3],"secret":"s".repeat(32)});
        let parse = |v: &serde_json::Value| installed(&serde_json::to_vec(v).unwrap()).err();
        // Everything but the certificate is accepted up to here.
        assert_eq!(parse(&base), Some(Failure::Denied));
        for (field, value) in [
            ("protocol", serde_json::json!(4)),
            ("relay_handle", serde_json::json!("other")),
            ("hostname", serde_json::json!("relay.example.org/x")),
            ("hostname", serde_json::json!("9.9.9.9")),
            ("secret", serde_json::json!("short")),
            ("secret", serde_json::json!("s".repeat(257))),
            ("secret", serde_json::json!(format!("{} x", "s".repeat(32)))),
            ("ca_der", serde_json::json!([])),
            ("until_ms", serde_json::json!(1)),
        ] {
            let mut bad = base.clone();
            bad[field] = value;
            assert_eq!(parse(&bad), Some(Failure::BadRequest), "{field}");
        }
    }
}
