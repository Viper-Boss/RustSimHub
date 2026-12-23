// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::keygen;
use ed25519_dalek::{Signer, SigningKey};
use rustsimhub_auth::Auth;

use rustsimhub_domain::SmsState;
use rustsimhub_forwarder::{Policy, Queue};
use rustsimhub_storage::{IncomingSms, LineObservation, LineStatus, SmsRequest};
use std::os::unix::fs::{symlink, PermissionsExt};

fn dir() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
    d
}
struct Device {
    root: tempfile::TempDir,
    keys: tempfile::TempDir,
    out: tempfile::TempDir,
    pin: [u8; 32],
    owner: SigningKey,
}
fn login(auth: &mut Auth, key: &SigningKey) -> rustsimhub_auth::Result<String> {
    let c = auth.login_challenge(key.verifying_key().to_bytes())?;
    let token = auth.login_finish(&c.id, &key.sign(&c.transcript).to_bytes())?;
    Ok(token.expose().to_owned())
}
impl Device {
    fn state(&self) -> PathBuf {
        self.root.path().join("state")
    }
    fn identity(&self) -> PathBuf {
        self.root.path().join("identity")
    }
    fn key(&self) -> PathBuf {
        self.keys.path().join("recovery.agekey")
    }
    fn file(&self) -> PathBuf {
        self.out.path().join("device.age")
    }
    fn export(&self) -> Result<Report> {
        let public = self.keys.path().join("recipient.txt");
        export(&self.state(), &self.identity(), &public, &self.file())
    }
    /// A used device: an owner, messages, an unsent and an unconfirmed SMS,
    /// settings, and forwarding that is switched on.
    fn new() -> Self {
        let (root, keys, out) = (dir(), dir(), dir());
        for name in ["state", "identity", "state/forwarding"] {
            private_dir(&root.path().join(name)).unwrap();
        }
        keygen(keys.path()).unwrap();
        let state = root.path().join("state");
        let identity = Identity::open(root.path().join("identity")).unwrap();
        let pin = identity.public_key();
        let owner = SigningKey::from_bytes(&[41; 32]);
        let store = Store::open(&state).unwrap();
        let h = store.handle();
        let mut auth = Auth::new(identity, h.clone()).unwrap();
        let c = auth
            .bootstrap_challenge(owner.verifying_key().to_bytes())
            .unwrap();
        auth.bootstrap_finish(&c.id, &owner.sign(&c.transcript).to_bytes())
            .unwrap();
        let line = h
            .observe_line(LineObservation {
                backend: "synthetic".into(),
                fingerprint: Some([1; 32]),
                status: LineStatus::Ready,
            })
            .unwrap()
            .line;
        let mut ids = vec![];
        for n in 0..3 {
            ids.push(
                h.receive_sms(IncomingSms {
                    line,
                    source: format!("synthetic-{n}"),
                    sender: "synthetic".into(),
                    timestamp: format!("2026-12-0{}T00:00:00Z", n + 1),
                    text: format!("synthetic private text {n}"),
                    data: vec![],
                })
                .unwrap()
                .id,
            );
        }
        for n in ["prepared", "submitting"] {
            let op = h
                .prepare_sms(SmsRequest {
                    client_id: "owner".into(),
                    idempotency_key: n.into(),
                    line,
                    recipient: "10010".into(),
                    text: "synthetic".into(),
                })
                .unwrap();
            if n == "submitting" {
                h.begin_submit(&op.id, "owner").unwrap();
            }
        }
        let read = format!("{{\"sms\":[\"{}\"],\"calls\":[],\"connected\":[]}}", ids[0]);
        write_private_new(&state.join("indicator-read.json"), read.as_bytes()).unwrap();
        write_private_new(&state.join("display-numbers.json"), b"{}").unwrap();
        write_private_new(&state.join("nassimhub-bluetooth.json"), b"{}").unwrap();
        let token = login(&mut auth, &owner).unwrap();
        let binding = Binding::from_owner(&mut auth, &token).unwrap();
        let policy: Policy = serde_json::from_value(serde_json::json!({
            "enabled": true,
            "targets": [{"id":"11111111-1111-4111-8111-111111111111","destination":
                {"kind":"webhook","url":"https://example.invalid/hook","bearer":"synthetic-secret"}}],
            "rules": [{"id":"33333333-3333-4333-8333-333333333333",
                "targets":["11111111-1111-4111-8111-111111111111"],"share":"notice"}]
        }))
        .unwrap();
        let mut queue = Queue::open(&state.join("forwarding"), binding.clone()).unwrap();
        let request = "22222222-2222-4222-8222-222222222222";
        queue
            .configure(&binding, 0, request, policy, h.inbox_event_head().unwrap())
            .unwrap();
        Self {
            root,
            keys,
            out,
            pin,
            owner,
        }
    }
}
fn tree(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = vec![];
    let mut pending = vec![root.to_owned()];
    while let Some(path) = pending.pop() {
        for entry in fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push((path.clone(), fs::read(&path).unwrap()));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn migration_keeps_data_and_settings_but_revives_no_access_and_sends_nothing() {
    let d = Device::new();
    let before = tree(&d.state().join("forwarding"));
    let report = d.export().unwrap();
    assert_eq!(report.counts.messages, 3);
    assert!(report.forwarding_included);
    assert!(!report.contents.iter().any(|n| n.contains("bluetooth")));
    assert_eq!(tree(&d.state().join("forwarding")), before);
    // The source still works, and the file shows no content.
    let raw = fs::read(d.file()).unwrap();
    for secret in [
        b"synthetic private text".as_slice(),
        b"synthetic-secret",
        b"identity",
    ] {
        assert!(!raw.windows(secret.len()).any(|w| w == secret));
    }
    let old_realm = Frozen::open(d.state()).unwrap().realm().unwrap();
    assert_eq!(verify(&d.key(), &d.file(), d.pin).unwrap(), report);
    assert_eq!(fs::read_dir(d.out.path()).unwrap().count(), 1);

    let target = dir();
    let new = target.path().join("core");
    assert_eq!(import(&d.key(), &d.file(), d.pin, &new).unwrap(), report);
    for (path, _) in tree(&new) {
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{path:?}");
    }
    assert_eq!(fs::read_dir(target.path()).unwrap().count(), 1);
    let store = Store::open(new.join("state")).unwrap();
    let h = store.handle();
    assert_eq!(h.counts().unwrap(), report.counts);
    assert_ne!(h.inbox_event_head().unwrap().db_epoch, old_realm);
    let page = h.inbox(None, 16).unwrap();
    let ledger = fs::read_to_string(new.join("state/indicator-read.json")).unwrap();
    assert!(ledger.contains(&page.messages[0].id));
    let detail = h.sms_detail(page.messages[2].id.clone()).unwrap();
    assert_eq!(detail.text, "synthetic private text 2");
    let mut auth = Auth::open(new.join("identity"), h.clone()).unwrap();
    assert_eq!(auth.public_key(), d.pin);
    // The owner proves the key again at the device. Until then nobody gets in.
    assert!(login(&mut auth, &d.owner).is_err());
    let forwarding = new.join("state/forwarding");
    assert!(Queue::open_current(&forwarding, &auth).is_err());
    let c = auth
        .recovery_challenge(d.owner.verifying_key().to_bytes())
        .unwrap();
    auth.recovery_finish(&c.id, &d.owner.sign(&c.transcript).to_bytes())
        .unwrap();
    login(&mut auth, &d.owner).unwrap();
    let queue = Queue::open_current(&forwarding, &auth).unwrap();
    let binding = queue.current_binding(&auth).unwrap();
    let (_, saved) = {
        drop(queue);
        rustsimhub_forwarder::export_configuration(&forwarding)
            .unwrap()
            .unwrap()
    };
    let saved: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(saved["policy"]["enabled"], false);
    assert_eq!(
        saved["policy"]["targets"][0]["destination"]["bearer"],
        "synthetic-secret"
    );
    assert_ne!(binding.realm, old_realm);
}

#[test]
fn unsent_and_unconfirmed_messages_are_unknown_after_a_restore() {
    let d = Device::new();
    d.export().unwrap();
    let target = dir();
    let new = target.path().join("core");
    import(&d.key(), &d.file(), d.pin, &new).unwrap();
    let store = Store::open(new.join("state")).unwrap();
    let h = store.handle();
    let line = h.line_epoch().unwrap();
    for key in ["prepared", "submitting"] {
        // The same request returns the old operation and does not start another.
        let op = h
            .prepare_sms(SmsRequest {
                client_id: "owner".into(),
                idempotency_key: key.into(),
                line,
                recipient: "10010".into(),
                text: "synthetic".into(),
            })
            .unwrap();
        assert_eq!(op.state, SmsState::Unknown);
        assert!(h.begin_submit(&op.id, "owner").is_err());
    }
}

#[test]
fn damaged_foreign_or_mixed_backups_leave_no_files() {
    let d = Device::new();
    d.export().unwrap();
    let raw = fs::read(d.file()).unwrap();
    let target = dir();
    let new = target.path().join("core");
    let refuse = |name: &str, bytes: &[u8]| {
        let path = d.out.path().join(name);
        write_private_new(&path, bytes).unwrap();
        assert!(import(&d.key(), &path, d.pin, &new).is_err(), "{name}");
        assert!(verify(&d.key(), &path, d.pin).is_err(), "{name}");
        assert_eq!(fs::read_dir(target.path()).unwrap().count(), 0, "{name}");
        fs::remove_file(path).unwrap();
        assert_eq!(fs::read_dir(d.out.path()).unwrap().count(), 1, "{name}");
    };
    for at in [0, raw.len() / 2, raw.len() - 1] {
        let mut changed = raw.clone();
        changed[at] ^= 1;
        refuse("flipped", &changed);
    }
    refuse("empty", b"");
    refuse("cut", &raw[..raw.len() - 1]);
    refuse("half", &raw[..raw.len() / 2]);
    refuse("longer", &[raw.as_slice(), b"x"].concat());

    // Correctly encrypted, but the content is not one consistent backup.
    let to = recipient(&d.keys.path().join("recipient.txt")).unwrap();
    let plain = decrypt(&private_key(&d.key()).unwrap(), &raw, MAX_BUNDLE).unwrap();
    let length = u32::from_be_bytes(plain[8..12].try_into().unwrap()) as usize;
    let manifest: serde_json::Value = serde_json::from_slice(&plain[12..12 + length]).unwrap();
    let pack = |manifest: &serde_json::Value, body: &[u8]| {
        let header = serde_json::to_vec(manifest).unwrap();
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&(header.len() as u32).to_be_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(body);
        encrypt(&to, &out).unwrap()
    };
    let body = &plain[12 + length..];
    let edit = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut m = manifest.clone();
        change(&mut m);
        pack(&m, body)
    };
    refuse("newer", &edit(&|m| m["format"] = 2.into()));
    refuse("other-realm", &edit(&|m| m["realm"] = "other".into()));
    refuse("counts", &edit(&|m| m["counts"]["messages"] = 4.into()));
    refuse(
        "path",
        &edit(&|m| m["entries"][2]["name"] = "../outside".into()),
    );
    refuse(
        "duplicate",
        &edit(&|m| m["entries"][2]["name"] = SEED.into()),
    );
    refuse("trailing", &pack(&manifest, &[body, b"x"].concat()));

    // Another device's identity with this device's messages.
    let other = Device::new();
    fs::remove_file(d.file()).unwrap();
    let public = d.keys.path().join("recipient.txt");
    assert!(export(&d.state(), &other.identity(), &public, &d.file()).is_err());
    assert_eq!(fs::read_dir(d.out.path()).unwrap().count(), 0);

    d.export().unwrap();
    let (wrong_key, wrong_pin) = (other.key(), other.pin);
    assert!(import(&wrong_key, &d.file(), d.pin, &new).is_err());
    assert!(import(&d.key(), &d.file(), wrong_pin, &new).is_err());
    assert_eq!(fs::read_dir(target.path()).unwrap().count(), 0);
}

#[test]
fn running_devices_existing_targets_links_and_damaged_settings_are_refused() {
    let d = Device::new();
    let running = Store::open(d.state()).unwrap();
    assert!(d.export().is_err());
    drop(running);
    let settings = d.state().join("prepaid-activation.json");
    write_private_new(&settings, b"{").unwrap();
    assert!(d.export().is_err());
    fs::remove_file(&settings).unwrap();
    symlink(d.state().join("display-numbers.json"), &settings).unwrap();
    assert!(d.export().is_err());
    fs::remove_file(&settings).unwrap();
    assert_eq!(fs::read_dir(d.out.path()).unwrap().count(), 0);
    d.export().unwrap();
    let saved = fs::read(d.file()).unwrap();
    assert!(d.export().is_err());
    assert_eq!(fs::read(d.file()).unwrap(), saved);

    let target = dir();
    let new = target.path().join("core");
    private_dir(&new).unwrap();
    write_private_new(&new.join("keep"), b"existing").unwrap();
    assert!(import(&d.key(), &d.file(), d.pin, &new).is_err());
    assert_eq!(fs::read(new.join("keep")).unwrap(), b"existing");
    assert!(import(&d.key(), &d.file(), d.pin, Path::new("relative")).is_err());
    let link = target.path().join("link");
    symlink(target.path().join("absent"), &link).unwrap();
    assert!(import(&d.key(), &d.file(), d.pin, &link).is_err());
    fs::set_permissions(target.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(import(&d.key(), &d.file(), d.pin, &target.path().join("x")).is_err());
    assert_eq!(fs::read_dir(target.path()).unwrap().count(), 2);
}
