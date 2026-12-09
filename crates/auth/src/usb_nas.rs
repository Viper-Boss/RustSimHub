// SPDX-License-Identifier: AGPL-3.0-only
//! Trust established by Core's physical USB maintenance channel. This binding
//! does not issue a browser session or grant access to the legacy NAS bridge.
use super::{read_private, write_private_new, Auth, Error, Result};
use ed25519_dalek::{Signature, VerifyingKey};
use rustsimhub_domain::UsbVoiceMode;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

const BINDING: &str = "usb-nas-binding.json";
const DOMAIN: &[u8] = b"RustSimHub.UsbNas.v1\0";

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Info,
    Bind { proof: Proof },
    Verify { proof: Proof },
    Telemetry { proof: Proof },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    device_key: String,
    generation: u32,
    nas_key: String,
    nonce: String,
    signature: String,
}

#[derive(Serialize)]
pub struct Reply {
    pub protocol: u8,
    pub device_key: String,
    pub generation: u32,
    pub nas_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub telemetry: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    generation: u32,
    nas_key: Option<String>,
    #[serde(default, skip_serializing_if = "is_independent")]
    voice_mode: UsbVoiceMode,
}

fn is_independent(mode: &UsbVoiceMode) -> bool {
    *mode == UsbVoiceMode::Independent
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct UsbVoicePreference {
    pub generation: u32,
    pub preferred: UsbVoiceMode,
}

impl Binding {
    fn load(directory: &Path) -> Result<Self> {
        let path = directory.join(BINDING);
        match fs::symlink_metadata(&path) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(_) => return Err(Error::Io),
        }
        let binding: Self =
            serde_json::from_slice(&read_private(&path, 256)?).map_err(|_| Error::Storage)?;
        match (&binding.nas_key, binding.generation) {
            (None, 0) if binding.voice_mode == UsbVoiceMode::Independent => Ok(binding),
            (Some(key), 1..) if key_bytes(key).is_ok() => Ok(binding),
            _ => Err(Error::Storage),
        }
    }

    fn save(&self, directory: &Path) -> Result<()> {
        let pending = directory.join(".usb-nas-binding.pending");
        match fs::remove_file(&pending) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(Error::Io),
        }
        let data = serde_json::to_vec(self).map_err(|_| Error::Storage)?;
        write_private_new(&pending, &data)?;
        fs::rename(pending, directory.join(BINDING)).map_err(|_| Error::Io)?;
        fs::File::open(directory)
            .and_then(|file| file.sync_all())
            .map_err(|_| Error::Io)
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn decode<const N: usize>(text: &str) -> Result<[u8; N]> {
    if text.len() != 2 * N
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(Error::InvalidInput);
    }
    let mut result = [0; N];
    for (i, byte) in result.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).map_err(|_| Error::InvalidInput)?;
    }
    Ok(result)
}

fn key_bytes(text: &str) -> Result<VerifyingKey> {
    VerifyingKey::from_bytes(&decode::<32>(text)?)
        .ok()
        .filter(|key| !key.is_weak())
        .ok_or(Error::InvalidInput)
}

fn transcript(
    operation: u8,
    device: &[u8; 32],
    generation: u32,
    nas: &[u8; 32],
    nonce: &[u8; 32],
    status: &[u8],
) -> Vec<u8> {
    let mut bytes = DOMAIN.to_vec();
    bytes.push(operation);
    bytes.extend_from_slice(device);
    bytes.extend_from_slice(&generation.to_be_bytes());
    bytes.extend_from_slice(nas);
    bytes.extend_from_slice(nonce);
    bytes.extend_from_slice(status);
    bytes
}

impl Auth {
    pub fn usb_voice_preference(
        &mut self,
        directory: &Path,
        token: &str,
    ) -> Result<UsbVoicePreference> {
        self.owner_session(token)?;
        let binding = Binding::load(directory)?;
        Ok(UsbVoicePreference {
            generation: binding.generation,
            preferred: binding.voice_mode,
        })
    }

    pub fn set_usb_voice_preference(
        &mut self,
        directory: &Path,
        token: &str,
        expected_generation: u32,
        expected: UsbVoiceMode,
        preferred: UsbVoiceMode,
    ) -> Result<UsbVoicePreference> {
        self.recent_owner(token)?;
        let mut binding = Binding::load(directory)?;
        if binding.generation != expected_generation || binding.voice_mode != expected {
            return Err(Error::RecordsChanged);
        }
        if preferred == UsbVoiceMode::NasSimHub && binding.nas_key.is_none() {
            return Err(Error::Forbidden);
        }
        if binding.voice_mode != preferred {
            binding.voice_mode = preferred;
            binding.save(directory)?;
        }
        Ok(UsbVoicePreference {
            generation: binding.generation,
            preferred,
        })
    }

    /// Call only after authenticating the local USB maintenance peer. Receipt
    /// signatures cannot be confused with ordinary login or setup proofs.
    pub fn usb_nas(
        &self,
        directory: &Path,
        request: Request,
        sample: impl FnOnce() -> serde_json::Value,
    ) -> Result<Reply> {
        let mut binding = Binding::load(directory)?;
        let device = self.public_key();
        let mut reply = Reply {
            protocol: 1,
            device_key: hex(&device),
            generation: binding.generation,
            nas_key: binding.nas_key.clone(),
            status: None,
            signature: None,
            telemetry: None,
        };
        let (operation, proof) = match request {
            Request::Info => return Ok(reply),
            Request::Bind { proof } => (1, proof),
            Request::Verify { proof } => (2, proof),
            Request::Telemetry { proof } => (3, proof),
        };
        if decode::<32>(&proof.device_key)? != device || proof.generation != binding.generation {
            return Err(Error::RecordsChanged);
        }
        let key = key_bytes(&proof.nas_key)?;
        let nas = key.to_bytes();
        let nonce = decode::<32>(&proof.nonce)?;
        let signature = Signature::from_bytes(&decode::<64>(&proof.signature)?);
        key.verify_strict(
            &transcript(operation, &device, binding.generation, &nas, &nonce, b""),
            &signature,
        )
        .map_err(|_| Error::Forbidden)?;

        if operation == 1 {
            if binding.nas_key.as_deref() != Some(&proof.nas_key) {
                binding.generation = binding.generation.checked_add(1).ok_or(Error::Storage)?;
                binding.nas_key = Some(proof.nas_key);
                binding.voice_mode = UsbVoiceMode::Independent;
                binding.save(directory)?;
            }
        } else if binding.nas_key.as_deref() != Some(&proof.nas_key) {
            return Err(Error::Forbidden);
        } else {
            use rustsimhub_storage::LineStatus;
            reply.status = Some(match self.store.line_status()?.status {
                LineStatus::Ready => "ready",
                LineStatus::Absent => "absent",
                LineStatus::Locked => "locked",
                LineStatus::Observing => "observing",
                LineStatus::Unavailable => "unavailable",
            });
        }
        reply.generation = binding.generation;
        reply.nas_key = binding.nas_key;
        let mut payload = reply.status.unwrap_or_default().as_bytes().to_vec();
        if operation == 3 {
            let mut telemetry = sample();
            telemetry["voice_preference"] =
                serde_json::to_value(binding.voice_mode).map_err(|_| Error::InvalidInput)?;
            let telemetry = telemetry.to_string();
            if telemetry.len() > 2048 {
                return Err(Error::InvalidInput);
            }
            payload.push(0);
            payload.extend_from_slice(telemetry.as_bytes());
            reply.telemetry = Some(telemetry);
        }
        reply.signature = Some(hex(&self.identity.sign(&transcript(
            operation + 0x80,
            &device,
            reply.generation,
            &nas,
            &nonce,
            &payload,
        ))));
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signature, Signer, SigningKey};
    use rustsimhub_storage::Store;
    use std::os::unix::fs::PermissionsExt;

    fn signed(auth: &Auth, key: &SigningKey, gen: u32, operation: u8) -> Proof {
        let device = auth.public_key();
        let nas = key.verifying_key().to_bytes();
        let nonce = [19; 32];
        Proof {
            device_key: hex(&device),
            generation: gen,
            nas_key: hex(&nas),
            nonce: hex(&nonce),
            signature: hex(&key
                .sign(&transcript(operation, &device, gen, &nas, &nonce, b""))
                .to_bytes()),
        }
    }

    #[test]
    fn bind_verify_repeat_and_replace_with_a_fresh_generation() {
        let state = tempfile::tempdir().unwrap();
        let identity = tempfile::tempdir().unwrap();
        for directory in [&state, &identity] {
            fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        }
        let store = Store::open(state.path()).unwrap();
        let auth = Auth::open(identity.path(), store.handle()).unwrap();
        let path = state.path();
        let first = SigningKey::from_bytes(&[7; 32]);
        let second = SigningKey::from_bytes(&[8; 32]);
        let unpaired = auth
            .usb_nas(path, Request::Info, || unreachable!())
            .unwrap();
        assert!(unpaired.nas_key.is_none());
        assert_eq!(unpaired.generation, 0);

        let mut altered = signed(&auth, &first, 0, 1);
        altered.signature.replace_range(..2, "ff");
        assert!(matches!(
            auth.usb_nas(path, Request::Bind { proof: altered }, || unreachable!()),
            Err(Error::Forbidden)
        ));
        assert!(!path.join(BINDING).exists());
        let reply = auth
            .usb_nas(
                path,
                Request::Bind {
                    proof: signed(&auth, &first, 0, 1),
                },
                || unreachable!(),
            )
            .unwrap();
        assert_eq!(reply.generation, 1);
        assert!(matches!(
            auth.usb_nas(
                path,
                Request::Bind {
                    proof: signed(&auth, &first, 0, 1)
                },
                || unreachable!(),
            ),
            Err(Error::RecordsChanged)
        ));
        assert_eq!(
            auth.usb_nas(
                path,
                Request::Bind {
                    proof: signed(&auth, &first, 1, 1)
                },
                || unreachable!(),
            )
            .unwrap()
            .generation,
            1
        );

        let replacement = auth
            .usb_nas(
                path,
                Request::Bind {
                    proof: signed(&auth, &second, 1, 1),
                },
                || unreachable!(),
            )
            .unwrap();
        assert_eq!(replacement.generation, 2);
        assert!(matches!(
            auth.usb_nas(
                path,
                Request::Verify {
                    proof: signed(&auth, &first, 2, 2)
                },
                || unreachable!(),
            ),
            Err(Error::Forbidden)
        ));
        let verify = auth
            .usb_nas(
                path,
                Request::Verify {
                    proof: signed(&auth, &second, 2, 2),
                },
                || unreachable!(),
            )
            .unwrap();
        let data = transcript(
            0x82,
            &auth.public_key(),
            2,
            &second.verifying_key().to_bytes(),
            &[19; 32],
            verify.status.unwrap().as_bytes(),
        );
        let sig = Signature::from_bytes(&decode(&verify.signature.unwrap()).unwrap());
        VerifyingKey::from_bytes(&auth.public_key())
            .unwrap()
            .verify_strict(&data, &sig)
            .unwrap();
        assert_eq!(
            auth.usb_nas(path, Request::Info, || unreachable!())
                .unwrap()
                .nas_key,
            replacement.nas_key
        );
        assert!(matches!(
            auth.usb_nas(
                path,
                Request::Telemetry {
                    proof: signed(&auth, &first, 2, 3)
                },
                || unreachable!(),
            ),
            Err(Error::Forbidden)
        ));
        let reading = auth
            .usb_nas(
                path,
                Request::Telemetry {
                    proof: signed(&auth, &second, 2, 3),
                },
                || serde_json::json!({"schema":1,"firmware_epoch":139}),
            )
            .unwrap();
        let mut payload = reading.status.unwrap().as_bytes().to_vec();
        payload.push(0);
        payload.extend_from_slice(reading.telemetry.unwrap().as_bytes());
        let message = |payload: &[u8]| {
            transcript(
                0x83,
                &auth.public_key(),
                2,
                &second.verifying_key().to_bytes(),
                &[19; 32],
                payload,
            )
        };
        let signature = Signature::from_bytes(&decode(&reading.signature.unwrap()).unwrap());
        let device = VerifyingKey::from_bytes(&auth.public_key()).unwrap();
        device
            .verify_strict(&message(&payload), &signature)
            .unwrap();
        payload.push(b' ');
        assert!(device
            .verify_strict(&message(&payload), &signature)
            .is_err());
        fs::write(path.join(BINDING), b"bad state").unwrap();
        assert!(matches!(
            auth.usb_nas(path, Request::Info, || unreachable!()),
            Err(Error::Storage)
        ));
    }

    #[test]
    fn only_the_owner_can_choose_a_mode_for_the_current_usb_binding() {
        let state = tempfile::tempdir().unwrap();
        let identity = tempfile::tempdir().unwrap();
        for directory in [&state, &identity] {
            fs::set_permissions(directory.path(), fs::Permissions::from_mode(0o700)).unwrap();
        }
        let path = state.path();
        let store = Store::open(path).unwrap();
        let owner_key = SigningKey::from_bytes(&[23; 32]);
        let peer = SigningKey::from_bytes(&[29; 32]);
        let replacement = SigningKey::from_bytes(&[31; 32]);
        store
            .handle()
            .bootstrap_owner(owner_key.verifying_key().to_bytes())
            .unwrap();
        let mut auth = Auth::open(identity.path(), store.handle()).unwrap();
        let login = auth
            .login_challenge(owner_key.verifying_key().to_bytes())
            .unwrap();
        let owner = auth
            .login_finish(&login.id, &owner_key.sign(&login.transcript).to_bytes())
            .unwrap();
        let local = UsbVoiceMode::Independent;
        let nas = UsbVoiceMode::NasSimHub;
        assert_eq!(
            auth.usb_voice_preference(path, owner.expose())
                .unwrap()
                .preferred,
            local
        );
        assert!(matches!(
            auth.set_usb_voice_preference(path, owner.expose(), 0, local, nas),
            Err(Error::Forbidden)
        ));
        let proof = signed(&auth, &peer, 0, 1);
        auth.usb_nas(path, Request::Bind { proof }, || unreachable!())
            .unwrap();
        assert!(auth
            .set_usb_voice_preference(path, "invalid", 1, local, nas)
            .is_err());
        assert!(matches!(
            auth.set_usb_voice_preference(path, owner.expose(), 0, local, nas),
            Err(Error::RecordsChanged)
        ));
        assert_eq!(
            auth.set_usb_voice_preference(path, owner.expose(), 1, local, nas)
                .unwrap()
                .preferred,
            nas
        );
        let d = signed(&auth, &peer, 1, 3);
        let reading = auth
            .usb_nas(
                path,
                Request::Telemetry { proof: d },
                || serde_json::json!({"schema":1}),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&reading.telemetry.unwrap()).unwrap()
                ["voice_preference"],
            "nassimhub"
        );
        let proof = signed(&auth, &replacement, 1, 1);
        auth.usb_nas(path, Request::Bind { proof }, || unreachable!())
            .unwrap();
        assert_eq!(
            auth.usb_voice_preference(path, owner.expose()).unwrap(),
            UsbVoicePreference {
                generation: 2,
                preferred: local
            }
        );
    }
}
