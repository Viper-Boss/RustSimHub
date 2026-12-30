// SPDX-License-Identifier: AGPL-3.0-only
#![forbid(unsafe_code)]
use serde::{Deserialize, Serialize};
use std::io::{self, Read, Write};
#[cfg(test)]
mod airsim_pcm_tests;
mod auth;
#[cfg(test)]
mod recovery_grant_tests;
pub mod update_health;
pub use auth::{
    parse_auth_request, parse_legacy_query, wifi_credentials_valid, AuthCommand, AuthRequest,
    DeviceBadge, LegacyBindingExpectation, LegacyQuery, NknOwner, SimRecord, SipAccountChange,
    SipLine, UpdateBackup, UpdateBackupDeletion, UpdateBackups, UpdateCleanup, UpdateRunPhase,
    UpdateRunRecord, UpdateSettings, UpdateSlot, UpdateUpload, UpdateUploadBinding,
    UpdateUploadRecord, UsbShareDns, UsbShareExpected, WifiPreference, AIRSIM_MAX_BODY,
    AUTH_PROTOCOL, LEGACY_QUERY_MAX_BYTES, UPDATE_BACKUPS_PATH, UPDATE_BUNDLE_LIMIT,
    UPDATE_CLEANUP_LIMIT, UPDATE_CLEANUP_PATH, UPDATE_DELETE_BACKUP, UPDATE_INBOX_ACCEPTED,
    UPDATE_INBOX_HEADER_LIMIT, UPDATE_INBOX_NAME, UPDATE_MANAGE_SCOPE, UPDATE_RUN_LIMIT,
    UPDATE_RUN_PATH,
};
pub use rustsimhub_domain::{InboxCursor, NasEntity};

pub const MAX_FRAME: usize = 65_536;
pub const PROTOCOL: u16 = 1;

/// Correlation IDs are echoed in replies and may appear in diagnostics.
pub fn valid_request_id(id: &str) -> bool {
    id.len() <= 128 && !id.trim().is_empty() && !id.chars().any(char::is_control)
}

/// Frozen joint installation contract, shared with the privileged AP program.
pub fn setup_ap_installation_contract() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../../firmware/system/setup-ap/contract.json"
    ))
    .expect("compiled setup AP contract is valid JSON")
}

/// Compile-time provenance; Cargo tracks this environment input in its fingerprint.
pub fn build_source_sha256() -> Option<&'static str> {
    option_env!("RUSTSIMHUB_BUILD_SOURCE_SHA256").filter(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub protocol: u16,
    pub id: String,
    pub command: Command,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Health,
    Capabilities,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub protocol: u16,
    pub id: String,
    pub result: serde_json::Value,
}

pub fn check_len(len: u32) -> io::Result<usize> {
    if len == 0 || len as usize > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid frame size",
        ));
    }
    Ok(len as usize)
}

pub fn read_frame(reader: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut header = [0; 4];
    reader.read_exact(&mut header)?;
    let len = check_len(u32::from_be_bytes(header))?;
    let mut body = vec![0; len];
    reader.read_exact(&mut body)?;
    Ok(body)
}

pub fn write_frame(writer: &mut impl Write, body: &[u8]) -> io::Result<()> {
    if body.is_empty() || body.len() > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid frame size",
        ));
    }
    writer.write_all(&(body.len() as u32).to_be_bytes())?;
    writer.write_all(body)
}

pub fn parse_request(body: &[u8]) -> io::Result<Request> {
    let request: Request = serde_json::from_slice(body)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid request"))?;
    if request.protocol != PROTOCOL || request.id.is_empty() || request.id.len() > 128 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid protocol or request id",
        ));
    }
    Ok(request)
}

#[cfg(test)]
mod tests {
    #[test]
    fn joint_installation_contract_keeps_existing_business_and_explicit_authority() {
        let c = super::setup_ap_installation_contract();
        assert_eq!(c["auth_protocol"], super::AUTH_PROTOCOL);
        assert_eq!(c["database_schema"], 6);
        assert_eq!(c["core_mode"], "--serve-device-forwarding-managed-setup-ap");
        assert_eq!(c["owner_adoption"], 1);
        assert_eq!(c["application_format"], 2);
    }
    use super::*;
    #[test]
    fn untrusted_size_is_rejected_before_body_read() {
        for size in [0, u32::MAX, MAX_FRAME as u32 + 1] {
            assert_eq!(
                read_frame(&mut &size.to_be_bytes()[..]).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
    }
    #[test]
    fn truncated_frame_is_not_a_valid_request() {
        let mut bytes = vec![];
        write_frame(&mut bytes, b"abc").unwrap();
        bytes.pop();
        assert_eq!(
            read_frame(&mut &bytes[..]).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
    #[test]
    fn injected_roles_unknown_commands_and_versions_fail_closed() {
        for json in [
            r#"{"protocol":1,"id":"a","command":"health","role":"owner"}"#,
            r#"{"protocol":1,"id":"a","command":"shell"}"#,
            r#"{"protocol":99,"id":"a","command":"health"}"#,
            r#"{"protocol":1,"id":"","command":"health"}"#,
        ] {
            assert!(parse_request(json.as_bytes()).is_err());
        }
    }
}
