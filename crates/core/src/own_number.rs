// SPDX-License-Identifier: AGPL-3.0-only
//! Owner-managed display fallback, also visible to the paired NAS. Never sent to the modem, dialler or forwarding rules.
use rustsimhub_auth::{Auth, Error, Result};
use std::{collections::BTreeMap, fs, path::Path};

pub fn card(auth: &Auth, expected: u64) -> Option<String> {
    let (line, state, fp) = auth.current_sim_fingerprint().ok()?;
    if line.0 != expected || expected == 0 || state != "ready" {
        return None;
    }
    Some(crate::prepaid::sim_id_hex(&fp?))
}

type Numbers = BTreeMap<String, String>;
fn load(path: &Path) -> Result<Numbers> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Numbers::new()),
        Ok(m) if m.is_file() => {}
        _ => return Err(Error::Io),
    }
    let raw = rustsimhub_auth::read_private(path, 8192)?;
    serde_json::from_slice(&raw).map_err(|_| Error::Io)
}
fn valid(n: &str) -> bool {
    let digits = n.strip_prefix('+').unwrap_or(n);
    (3..=15).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit())
}
pub fn get(path: &Path, id: &str) -> Result<Option<String>> {
    Ok(load(path)?.remove(id).filter(|n| valid(n)))
}
// Caller holds the shared Auth lock across the card check and atomic replacement.
pub fn set(path: &Path, id: String, number: Option<String>) -> Result<()> {
    let mut numbers = load(path)?;
    match number {
        Some(n) if valid(&n) => {
            numbers.insert(id, n);
        }
        Some(_) => return Err(Error::InvalidInput),
        None => {
            numbers.remove(&id);
        }
    }
    if numbers.len() > 64 {
        return Err(Error::InvalidInput);
    }
    let tmp = path.with_extension("pending");
    match fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(Error::Io),
    }
    let data = serde_json::to_vec(&numbers).map_err(|_| Error::Io)?;
    rustsimhub_auth::write_private_new(&tmp, &data)?;
    fs::rename(tmp, path).map_err(|_| Error::Io)?;
    fs::File::open(path.parent().ok_or(Error::Io)?)
        .and_then(|f| f.sync_all())
        .map_err(|_| Error::Io)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_numbers_are_private_and_card_specific() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let p = dir.path().join("numbers.json");
        set(&p, "A".into(), Some("+12025550101".into())).unwrap();
        assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(get(&p, "B").unwrap(), None);
        for n in ["+", "++123", "123*", "1 23", "1234567890123456"] {
            assert!(set(&p, "A".into(), Some(n.into())).is_err());
        }
        assert_eq!(get(&p, "A").unwrap().as_deref(), Some("+12025550101"));
        set(&p, "A".into(), None).unwrap();
        assert_eq!(get(&p, "A").unwrap(), None);
    }
}
