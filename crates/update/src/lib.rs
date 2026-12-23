// SPDX-License-Identifier: AGPL-3.0-only
#![forbid(unsafe_code)]
//! Signed application manifests; never writes boot/rootfs or arbitrary paths.
pub mod bundle;
pub mod health;
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod product_native_fixture;
#[cfg(target_os = "linux")]
pub mod runtime_observation;
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
pub const MAX_MANIFEST: usize = 8192;
pub const MAX_PAYLOAD: u64 = 24 * 1024 * 1024;
#[cfg(not(feature = "ufi001c-release"))]
pub const BOARD: &str = "ufi003-v02";
#[cfg(feature = "ufi001c-release")]
pub const BOARD: &str = "ufi001c";
pub const BOARDS: [&str; 2] = ["ufi003-v02", "ufi001c"];
// Existing UFI001C A/B factory images contain this signed 130 manifest. Keep
// only this factory rollback accepted while new releases use the UFI001C tag.
const UFI001C_FACTORY_MANIFEST: &str =
    "f13cefef3335e9e95a927c5c0fa396f2451c49ed6d76d22986df16bb26db7a25";
pub const FILES: [&str; 5] = [
    "rustsimhub-core",
    "simhubctl",
    "rustsimhub-edge",
    "rustsimhub-audio-alsa",
    "Opus-COPYING.txt",
];
pub const FORWARDING_FILES: [&str; 6] = [
    "rustsimhub-core",
    "simhubctl",
    "rustsimhub-edge",
    "rustsimhub-audio-alsa",
    "rustsimhub-forwarder",
    "Opus-COPYING.txt",
];
/// Two exact signed payload sets; format 2 adds the native forwarder. The
/// signature envelope/domain remains v1 and covers the exact format field.
pub fn application_files(format: u16) -> Result<&'static [&'static str], Error> {
    match format {
        1 => Ok(&FILES),
        2 => Ok(&FORWARDING_FILES),
        _ => Err(Error::Invalid),
    }
}
const DOMAIN: &[u8] = b"RustSimHub.AppManifest.v1\0";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Denied,
    Invalid,
    Signature,
    Integrity,
    Board,
    Schema,
    Rollback,
    Busy,
    Io,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u16,
    pub kind: String,
    pub board: String,
    pub arch: String,
    pub epoch: u64,
    pub schema_min: u32,
    pub schema_max: u32,
    pub source_sha256: String,
    pub development_fixtures: bool,
    pub files: Vec<Entry>,
}
fn hash_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn compatible_board(target: &str, board: &str, manifest: &[u8]) -> bool {
    board == target
        || (target == "ufi001c"
            && board == "ufi003-v02"
            && hash_hex(manifest) == UFI001C_FACTORY_MANIFEST)
}
pub fn hex_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn signing_bytes(manifest: &[u8]) -> Result<Vec<u8>, Error> {
    if manifest.is_empty() || manifest.len() > MAX_MANIFEST {
        return Err(Error::Invalid);
    }
    let mut bytes = DOMAIN.to_vec();
    bytes.extend_from_slice(manifest);
    Ok(bytes)
}
/// Signature is over the exact bytes, not a reserialized JSON document.
pub fn verify(
    manifest: &[u8],
    signature: &[u8],
    public_key: &[u8; 32],
    schema: u32,
    floor: u64,
) -> Result<Manifest, Error> {
    let m = verify_manifest(manifest, signature, public_key)?;
    if !(m.schema_min..=m.schema_max).contains(&schema) {
        return Err(Error::Schema);
    }
    if m.epoch <= floor {
        return Err(Error::Rollback);
    }
    Ok(m)
}

/// The signed manifest of the running application, whichever board it is for.
/// Edge is one program shared by all boards, so it learns its board from here.
/// The updater never uses this: it accepts only its own compiled board.
pub fn verify_selected(
    manifest: &[u8],
    signature: &[u8],
    public_key: &[u8; 32],
) -> Result<(Manifest, &'static str), Error> {
    for board in BOARDS {
        match verify_manifest_for(board, manifest, signature, public_key) {
            Err(Error::Board) => {}
            result => return result.map(|manifest| (manifest, board)),
        }
    }
    Err(Error::Board)
}

fn verify_manifest(
    manifest: &[u8],
    signature: &[u8],
    public_key: &[u8; 32],
) -> Result<Manifest, Error> {
    verify_manifest_for(BOARD, manifest, signature, public_key)
}

fn verify_manifest_for(
    target: &str,
    manifest: &[u8],
    signature: &[u8],
    public_key: &[u8; 32],
) -> Result<Manifest, Error> {
    let signing = signing_bytes(manifest)?;
    let signature = Signature::from_slice(signature).map_err(|_| Error::Signature)?;
    let key = VerifyingKey::from_bytes(public_key).map_err(|_| Error::Signature)?;
    key.verify_strict(&signing, &signature)
        .map_err(|_| Error::Signature)?;
    let m: Manifest = serde_json::from_slice(manifest).map_err(|_| Error::Invalid)?;
    let names = application_files(m.format)?;
    if m.kind != "application"
        || m.arch != "aarch64-linux"
        || m.development_fixtures
        || m.epoch == 0
        || !hex_digest(&m.source_sha256)
    {
        return Err(Error::Invalid);
    }
    if !compatible_board(target, &m.board, manifest) {
        return Err(Error::Board);
    }
    if m.schema_min > m.schema_max {
        return Err(Error::Schema);
    }
    if m.files.len() != names.len() {
        return Err(Error::Invalid);
    }
    let mut total = 0u64;
    for (e, name) in m.files.iter().zip(names) {
        if e.name != *name || e.bytes == 0 || e.bytes > MAX_PAYLOAD || !hex_digest(&e.sha256) {
            return Err(Error::Invalid);
        }
        total = total.checked_add(e.bytes).ok_or(Error::Invalid)?;
    }
    if total > MAX_PAYLOAD {
        return Err(Error::Invalid);
    }
    Ok(m)
}
pub fn verify_payload(m: &Manifest, payloads: &[Vec<u8>]) -> Result<(), Error> {
    #[cfg(all(test, target_os = "linux"))]
    if product_native_fixture::enabled() {
        return verify_native_fixture(m, payloads);
    }
    verify_payload_machine(m, payloads, 183)
}
// A native isolated fixture must still pass all signed sizes/digests/ELF
// checks. This function/entrypoint does not exist in a production artifact.
#[cfg(test)]
pub(crate) fn verify_native_fixture(m: &Manifest, payloads: &[Vec<u8>]) -> Result<(), Error> {
    let machine = match std::env::consts::ARCH {
        "x86_64" => 62,
        "aarch64" => 183,
        _ => return Err(Error::Board),
    };
    verify_payload_machine(m, payloads, machine)
}
fn verify_payload_machine(
    m: &Manifest,
    payloads: &[impl AsRef<[u8]>],
    machine: u16,
) -> Result<(), Error> {
    let names = application_files(m.format)?;
    if payloads.len() != names.len()
        || m.files.len() != names.len()
        || m.files.iter().zip(names).any(|(e, n)| e.name != *n)
    {
        return Err(Error::Integrity);
    }
    for (e, bytes) in m.files.iter().zip(payloads) {
        let bytes = bytes.as_ref();
        if bytes.len() as u64 != e.bytes || hash_hex(bytes) != e.sha256 {
            return Err(Error::Integrity);
        }
        if e.name != "Opus-COPYING.txt"
            && (bytes.len() < 64
                || &bytes[..4] != b"\x7fELF"
                || bytes[4] != 2
                || bytes[5] != 1
                || bytes[6] != 1
                || !matches!(u16::from_le_bytes([bytes[16], bytes[17]]), 2 | 3)
                || u16::from_le_bytes([bytes[52], bytes[53]]) != 64
                || u16::from_le_bytes([bytes[18], bytes[19]]) != machine)
        {
            return Err(Error::Board);
        }
    }
    Ok(())
}
pub fn manifest_hash(bytes: &[u8]) -> String {
    hash_hex(bytes)
}
#[cfg(target_os = "linux")]
pub mod admission;
#[cfg(target_os = "linux")]
pub mod indicator;
#[cfg(target_os = "linux")]
pub mod store;
#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    pub(crate) fn fixture() -> (SigningKey, Manifest, Vec<Vec<u8>>) {
        let key = SigningKey::from_bytes(&[77; 32]);
        let payloads = FILES
            .iter()
            .map(|n| {
                if *n == "Opus-COPYING.txt" {
                    return b"synthetic license fixture".to_vec();
                }
                let mut b = vec![0; 64];
                b[..4].copy_from_slice(b"\x7fELF");
                b[4] = 2;
                b[5] = 1;
                b[6] = 1;
                b[16] = 2;
                b[18] = 183;
                b[52] = 64;
                b
            })
            .collect::<Vec<_>>();
        let m = Manifest {
            format: 1,
            kind: "application".into(),
            board: BOARD.into(),
            arch: "aarch64-linux".into(),
            epoch: 1,
            schema_min: 5,
            schema_max: 5,
            source_sha256: "a".repeat(64),
            development_fixtures: false,
            files: FILES
                .iter()
                .zip(&payloads)
                .map(|(n, b)| Entry {
                    name: (*n).into(),
                    bytes: b.len() as u64,
                    sha256: hash_hex(b),
                })
                .collect(),
        };
        (key, m, payloads)
    }
    #[test]
    fn exact_signature_payload_board_schema_and_epoch_are_enforced() {
        let (k, m, p) = fixture();
        let b = serde_json::to_vec(&m).unwrap();
        let s = k.sign(&signing_bytes(&b).unwrap());
        let v = verify(&b, &s.to_bytes(), &k.verifying_key().to_bytes(), 5, 0).unwrap();
        verify_payload(&v, &p).unwrap();
        assert_eq!(
            verify(&b, &s.to_bytes(), &k.verifying_key().to_bytes(), 6, 0).err(),
            Some(Error::Schema)
        );
        assert_eq!(
            verify(&b, &s.to_bytes(), &k.verifying_key().to_bytes(), 5, 1).err(),
            Some(Error::Rollback)
        );
        let mut changed = b.clone();
        changed.push(b' ');
        assert_eq!(
            verify(&changed, &s.to_bytes(), &k.verifying_key().to_bytes(), 5, 0).err(),
            Some(Error::Signature)
        );
        let mut changed = p;
        changed[1][25] = 1;
        assert_eq!(verify_payload(&v, &changed), Err(Error::Integrity));
    }
    #[test]
    fn signed_but_unsafe_manifests_are_rejected() {
        let (k, m, _) = fixture();
        let mut cases = vec![];
        let mut bad = m.clone();
        bad.files[0].name = "../boot".into();
        cases.push(bad);
        let mut bad = m.clone();
        bad.development_fixtures = true;
        cases.push(bad);
        let mut bad = m.clone();
        bad.kind = "system".into();
        cases.push(bad);
        let mut bad = m.clone();
        bad.board = "other-board".into();
        cases.push(bad);
        let mut bad = m.clone();
        bad.files[0].bytes = MAX_PAYLOAD + 1;
        cases.push(bad);
        for bad in cases {
            let b = serde_json::to_vec(&bad).unwrap();
            assert!(verify(
                &b,
                &k.sign(&signing_bytes(&b).unwrap()).to_bytes(),
                &k.verifying_key().to_bytes(),
                5,
                0
            )
            .is_err());
        }
    }
    #[test]
    fn signed_release_for_the_other_board_is_rejected() {
        let (key, mut manifest, _) = fixture();
        manifest.board = if cfg!(feature = "ufi001c-release") {
            "ufi003-v02".into()
        } else {
            "ufi001c".into()
        };
        manifest.epoch = 130;
        let bytes = serde_json::to_vec(&manifest).unwrap();
        let signature = key.sign(&signing_bytes(&bytes).unwrap()).to_bytes();
        assert_eq!(
            verify(&bytes, &signature, &key.verifying_key().to_bytes(), 5, 0).err(),
            Some(Error::Board)
        );
    }
    pub(crate) fn forwarding_fixture() -> (SigningKey, Manifest, Vec<Vec<u8>>) {
        let (k, mut m, mut payloads) = fixture();
        m.format = 2;
        let worker = payloads[0].clone();
        m.files.insert(
            4,
            Entry {
                name: "rustsimhub-forwarder".into(),
                bytes: worker.len() as u64,
                sha256: hash_hex(&worker),
            },
        );
        payloads.insert(4, worker);
        (k, m, payloads)
    }
    #[test]
    fn fixed_forwarding_group_is_signed_and_rejects_partial_cross_format_or_foreign_worker() {
        let (key, m, payloads) = forwarding_fixture();
        let sign = |m: &Manifest| {
            let b = serde_json::to_vec(m).unwrap();
            let sig = key.sign(&signing_bytes(&b).unwrap());
            verify(&b, &sig.to_bytes(), &key.verifying_key().to_bytes(), 5, 0)
        };
        let valid = sign(&m).unwrap();
        verify_payload(&valid, &payloads).unwrap();
        let mut wrong = m.clone();
        wrong.format = 1;
        assert!(sign(&wrong).is_err());
        let mut wrong = m.clone();
        wrong.files.remove(4);
        assert!(sign(&wrong).is_err());
        let mut wrong = m.clone();
        wrong.files.swap(3, 4);
        assert!(sign(&wrong).is_err());
        let mut wrong = m.clone();
        wrong.files[4].name = "../rustsimhub-forwarder".into();
        assert!(sign(&wrong).is_err());
        let mut wrong = m.clone();
        wrong.files[4].name = "rustsimhub-core".into();
        assert!(sign(&wrong).is_err());
        let mut partial = payloads.clone();
        partial.remove(4);
        assert!(verify_payload(&valid, &partial).is_err());
        let mut foreign = payloads;
        foreign[4][18] = 62;
        let mut foreign_manifest = m;
        foreign_manifest.files[4].sha256 = hash_hex(&foreign[4]);
        assert_eq!(
            verify_payload(&sign(&foreign_manifest).unwrap(), &foreign),
            Err(Error::Board)
        );
    }
}

#[cfg(target_os = "linux")]
pub mod product_admission;
#[cfg(target_os = "linux")]
pub mod product_materials;
#[cfg(target_os = "linux")]
#[path = "../../../tools/product-upgrade/recovery_child.rs"]
pub mod product_recovery_child;
#[cfg(target_os = "linux")]
mod verified_application;
#[cfg(test)]
mod digest_vectors {
    use super::*;

    #[test]
    fn locked_sha2_release_backend_keeps_standard_sha256_and_sha512_vectors() {
        assert_eq!(
            hash_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hash_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hash_hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        let digest = sha2::Sha512::digest(b"abc")
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        assert_eq!(digest, "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f");
    }
}
