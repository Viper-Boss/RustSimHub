// SPDX-License-Identifier: AGPL-3.0-only
//! Same-install, local, root-only maintenance snapshots. The SQLite writer
//! fences remain held. Never replace a database, authorization or app ledger.
use super::*;
use fs2::FileExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::Write,
    os::unix::fs::{fchown, DirBuilderExt},
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;
const BASE: &str = "/var/lib/rustsimhub/rustsimhub-v1";
const LIMIT: u64 = 2 * 1024 * 1024;
const PROFILE: u64 = 64 * 1024;
const PAIRS: [&str; 2] = ["airsim.json", "nassimhub-bluetooth.json"];
const PREF: &str = "update-preferences.json";
const CURRENT: &str = "current";
const UNDO: &str = "before-restore";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Gateway {
    identity: String,
    count: usize,
    rate: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    format: u32,
    saved_at: u64,
    owner: String,
    clients: u32,
    nas: u32,
    profiles: BTreeMap<String, String>,
    preferences: rustsimhub_wire::UpdateSettings,
    gateways: [Option<Gateway>; 2],
    forwarding: Option<rustsimhub_forwarder::RuleSnapshot>,
}

fn read(path: &Path, uid: u32, max: u64) -> Result<Option<Zeroizing<Vec<u8>>>> {
    let before = Observation::capture(path)?;
    if before.stamp.is_none() {
        return Ok(None);
    }
    let file = private_file(path, uid, 0o600, max)?;
    let mut bytes = Zeroizing::new(Vec::new());
    denied_io(file.take(max + 1).read_to_end(&mut bytes))?;
    if bytes.len() as u64 > max {
        return Err(Error::Integrity);
    }
    before.revalidate()?;
    Ok(Some(bytes))
}

fn load_gateway(path: &Path, uid: u32) -> Result<Option<(Gateway, Value)>> {
    let Some(data) = read(path, uid, 256 * 1024)? else {
        return Ok(None);
    };
    let v: Value = serde_json::from_slice(&data).map_err(|_| Error::Integrity)?;
    if v["format"] != 1 || !v["enabled"].is_boolean() {
        return Err(Error::Integrity);
    }
    let rate = v["pcm_rate"]
        .as_u64()
        .filter(|n| matches!(n, 8000 | 16000))
        .ok_or(Error::Integrity)?;
    let gateway = &v["gateway"];
    let agent = gateway["agent_id"].as_str().ok_or(Error::Integrity)?;
    let mut ids = gateway["pairings"]
        .as_array()
        .ok_or(Error::Integrity)?
        .iter()
        .map(|p| p["id"].as_str().ok_or(Error::Integrity))
        .collect::<Result<Vec<_>>>()?;
    ids.sort_unstable();
    let identity =
        manifest_hash(&serde_json::to_vec(&(agent, &ids)).map_err(|_| Error::Integrity)?);
    Ok(Some((
        Gateway {
            identity,
            count: ids.len(),
            rate,
        },
        v,
    )))
}

// Store fixed-format digests for integrity, not credentials for cross-device use.
fn identity(db: &Database) -> Result<(String, u32, u32)> {
    let conn = db._connection.as_ref().ok_or(Error::Busy)?;
    let (realm, device, owner, generation, clients, nas): (
        String,
        Vec<u8>,
        Vec<u8>,
        i64,
        u32,
        u32,
    ) = conn
        .query_row(
            "SELECT m.db_epoch, d.public_key, p.public_key,p.generation,
        (SELECT count(*) FROM principals WHERE active=1 AND kind='client'),
        (SELECT count(*) FROM principals WHERE active=1 AND kind='nas')
        FROM meta m, device_identity d, principals p
        WHERE m.singleton=1 AND d.singleton=1 AND p.kind='owner' AND p.active=1",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .map_err(|_| Error::Denied)?;
    if owner.len() != 32 || device.len() != 32 || generation <= 0 || realm.is_empty() {
        return Err(Error::Denied);
    }
    let scope = serde_json::to_vec(&(crate::BOARD, realm, device, owner, generation))
        .map_err(|_| Error::Integrity)?;
    Ok((manifest_hash(&scope), clients, nas))
}
fn rules(db: &Database) -> Result<rustsimhub_forwarder::RuleSnapshot> {
    let conn = db._connection.as_ref().ok_or(Error::Busy)?;
    let (binding,policy):(String,String)=conn.query_row(
        "SELECT binding,policy FROM meta WHERE singleton=1 AND length(CAST(policy AS BLOB))<=65536 AND length(CAST(binding AS BLOB))<=4096",[],
        |r|Ok((r.get(0)?,r.get(1)?))).map_err(|_|Error::Integrity)?;
    let policy = Zeroizing::new(policy);
    let binding = serde_json::from_str(&binding).map_err(|_| Error::Integrity)?;
    let policy = serde_json::from_str(&policy).map_err(|_| Error::Integrity)?;
    rustsimhub_forwarder::RuleSnapshot::capture(&binding, &policy).map_err(|_| Error::Integrity)
}
fn private_dir(path: &Path, uid: u32) -> Result<()> {
    let st = denied_io(fs::symlink_metadata(path))?;
    if !st.is_dir()
        || st.uid() != uid
        || st.mode() & 0o7777 != 0o700
        || denied_io(path.canonicalize())? != path
    {
        return Err(Error::Denied);
    }
    Ok(())
}
fn profile_name(s: &str) -> bool {
    s.ends_with(".nmconnection")
        && !s.starts_with('.')
        && s.len() <= 255
        && !s.contains('/')
        && !s.chars().any(char::is_control)
}
fn network(dir: &Path, uid: u32) -> Result<BTreeMap<String, String>> {
    private_dir(dir, uid)?;
    let before = Observation::capture(dir)?;
    let mut profiles = BTreeMap::new();
    let mut total = 0;
    for entry in denied_io(fs::read_dir(dir))? {
        let entry = denied_io(entry)?;
        let name = entry.file_name().into_string().map_err(|_| Error::Denied)?;
        if !name.ends_with(".nmconnection") || name == "rustsimhub-usb.nmconnection" {
            continue;
        }
        if !profile_name(&name) || profiles.len() >= 32 {
            return Err(Error::Denied);
        }
        let data = read(&entry.path(), uid, PROFILE)?.ok_or(Error::Busy)?;
        total += data.len();
        let body = std::str::from_utf8(&data).map_err(|_| Error::Integrity)?;
        if total > 512 * 1024 || !body.lines().any(|s| s == "[connection]") {
            return Err(Error::Integrity);
        }
        profiles.insert(name, body.to_owned());
    }
    before.revalidate()?;
    Ok(profiles)
}
fn capture(base: &Path, snapshot: &MaintenanceSnapshot, uid: u32, core: u32) -> Result<Snapshot> {
    snapshot.revalidate()?;
    let state = base.join("core/state");
    private_dir(&state, core)?;
    let (owner, clients, nas) = identity(&snapshot.business)?;
    let gateway = |index: usize| {
        load_gateway(&state.join(PAIRS[index]), core).map(|v| v.map(|(summary, _)| summary))
    };
    let preferences = read(&state.join(PREF), core, 1023)?
        .map(|bytes| serde_json::from_slice(&bytes).map_err(|_| Error::Integrity))
        .transpose()?
        .unwrap_or_default();
    let s = Snapshot {
        format: 1,
        saved_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Io)?
            .as_secs(),
        owner,
        clients,
        nas,
        preferences,
        profiles: network(&base.join("networkmanager"), uid)?,
        gateways: [gateway(0)?, gateway(1)?],
        forwarding: snapshot.outbox.as_ref().map(rules).transpose()?,
    };
    snapshot.revalidate()?;
    Ok(s)
}

fn replace(path: &Path, bytes: &[u8], uid: u32, limit: u64) -> Result<()> {
    let dir = path.parent().ok_or(Error::Invalid)?;
    private_dir(dir, uid)?;
    let before = Observation::capture(path)?;
    if before.stamp.is_some() {
        private_file(path, uid, 0o600, limit)?;
    }
    if bytes.len() as u64 > limit {
        return Err(Error::Invalid);
    }
    let mut nonce = [0_u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| Error::Io)?;
    let pending = dir.join(format!(".pending-{}", manifest_hash(&nonce)));
    let mut out = denied_io(
        OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&pending),
    )?;
    let result = (|| {
        denied_io(out.write_all(bytes))?;
        if rustix::process::geteuid().as_raw() != uid {
            denied_io(fchown(&out, Some(uid), Some(uid)))?;
        }
        denied_io(out.sync_all())?;
        if Observation::capture(&pending)?.stamp != Some(denied_io(out.metadata())?.into()) {
            return Err(Error::Busy);
        }
        before.revalidate()?;
        denied_io(fs::rename(&pending, path))?;
        denied_io(File::open(dir).and_then(|f| f.sync_all()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&pending);
    }
    result
}
fn encode(s: &Snapshot) -> Result<Zeroizing<Vec<u8>>> {
    let payload = Zeroizing::new(serde_json::to_vec(s).map_err(|_| Error::Integrity)?);
    let mut bytes = Zeroizing::new(manifest_hash(&payload).into_bytes());
    bytes.push(b'\n');
    bytes.extend_from_slice(&payload);
    Ok(bytes)
}
fn decode(bytes: &[u8], owner: &str) -> Result<Snapshot> {
    if bytes.len() < 66
        || bytes[64] != b'\n'
        || bytes[..64] != *manifest_hash(&bytes[65..]).as_bytes()
    {
        return Err(Error::Integrity);
    }
    let result: Snapshot = serde_json::from_slice(&bytes[65..]).map_err(|_| Error::Integrity)?;
    if result.format != 1 || result.owner != owner {
        return Err(Error::Denied);
    }
    Ok(result)
}
fn save(dir: &Path, slot: &str, s: &Snapshot, uid: u32) -> Result<()> {
    let bytes = encode(s)?;
    let path = dir.join(slot);
    if denied_io(fs2::available_space(dir))? < bytes.len() as u64 + 512 * 1024 {
        return Err(Error::Io);
    }
    // Confirm parseability and device binding before replacing the previous copy.
    decode(&bytes, &s.owner)?;
    replace(&path, &bytes, uid, LIMIT)?;
    let verify = read(&path, uid, LIMIT)?.ok_or(Error::Integrity)?;
    if *verify != *bytes {
        return Err(Error::Integrity);
    }
    Ok(())
}
fn open_dir(base: &Path, uid: u32, create: bool) -> Result<(PathBuf, File)> {
    let app = base.join("system/app");
    private_dir(&app, uid)?;
    let dir = app.join("config-snapshots");
    if create && Observation::capture(&dir)?.stamp.is_none() {
        denied_io(fs::DirBuilder::new().mode(0o700).create(&dir))?;
        denied_io(File::open(app).and_then(|f| f.sync_all()))?;
    }
    private_dir(&dir, uid)?;
    let lock = denied_io(File::open(&dir))?;
    FileExt::try_lock_exclusive(&lock).map_err(|_| Error::Busy)?;
    Ok((dir, lock))
}

pub(in crate::admission) fn save_checked(snapshot: &MaintenanceSnapshot) -> Result<()> {
    if rustix::process::geteuid().as_raw() != 0 {
        return Err(Error::Denied);
    }
    let base = Path::new(BASE);
    let (dir, _lock) = open_dir(base, 0, true)?;
    let current = capture(base, snapshot, 0, 986)?;
    save(&dir, CURRENT, &current, 0)
}
pub fn save_config_snapshot() -> Result<MaintenanceSnapshot> {
    let snapshot = MaintenanceSnapshot::observe()?;
    save_checked(&snapshot)?;
    Ok(snapshot)
}

fn report(s: &Snapshot) -> Value {
    let profile: Vec<_> = s
        .profiles
        .values()
        .enumerate()
        .map(|(n, v)| json!({"index":n+1,"digest_prefix":&manifest_hash(v.as_bytes())[..10]}))
        .collect();
    json!({"validated":true,"saved_at":s.saved_at,"network_profiles":profile,
      "clients":s.clients,"nas":s.nas,
      "airsim":s.gateways[0].as_ref().map(|g|g.count),"nas_gateway":s.gateways[1].as_ref().map(|g|g.count),
      "forwarding_rules":s.forwarding.as_ref().map(|r|r.count()),
      "system_preferences":true,"restores_pairing_credentials":false,"network_profile_may_include_password":true})
}
fn encoded<T: Serialize>(value: &T) -> Result<Zeroizing<Vec<u8>>> {
    Ok(Zeroizing::new(
        serde_json::to_vec(value).map_err(|_| Error::Invalid)?,
    ))
}

fn restore(base: &Path, s: &Snapshot, action: &[String], uid: u32, core: u32) -> Result<Value> {
    let state = base.join("core/state");
    let mut staged = false;
    match action {
        [k] if k == "system" => {
            replace(&state.join(PREF), &encoded(&s.preferences)?, core, 1023)?;
        }
        [k, index] if k == "network" => {
            let i = index
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .ok_or(Error::Invalid)?;
            let (name, body) = s.profiles.iter().nth(i).ok_or(Error::Invalid)?;
            if !profile_name(name)
                || name == "rustsimhub-usb.nmconnection"
                || !body.lines().any(|l| l == "[connection]")
            {
                return Err(Error::Denied);
            }
            let path = base.join("networkmanager").join(name);
            // Missing profiles may have deliberately been revoked.
            let old = read(&path, uid, PROFILE)?.ok_or(Error::Denied)?;
            let uuid = |body: &str| {
                body.lines()
                    .find_map(|l| l.strip_prefix("uuid="))
                    .map(str::to_owned)
            };
            let saved_uuid = uuid(body)
                .filter(|id| !id.is_empty())
                .ok_or(Error::Denied)?;
            if Some(saved_uuid) != uuid(std::str::from_utf8(&old).map_err(|_| Error::Integrity)?) {
                return Err(Error::Denied);
            }
            replace(&path, body.as_bytes(), uid, PROFILE)?;
        }
        [k] if k == "airsim" || k == "nas" => {
            let i = usize::from(k == "nas");
            let saved = s.gateways[i].as_ref().ok_or(Error::Denied)?;
            let path = state.join(PAIRS[i]);
            let (current, mut config) = load_gateway(&path, core)?.ok_or(Error::Denied)?;
            if current.identity != saved.identity || !matches!(saved.rate, 8000 | 16000) {
                return Err(Error::Denied);
            }
            config["pcm_rate"] = json!(saved.rate);
            replace(&path, &encoded(&config)?, core, 256 * 1024)?;
        }
        [k] if k == "forwarding" => {
            let rules = s.forwarding.as_ref().ok_or(Error::Denied)?;
            replace(
                &state.join("restore-rules.json"),
                &encoded(rules)?,
                core,
                128 * 1024,
            )?;
            staged = true;
        }
        _ => return Err(Error::Invalid),
    }
    Ok(json!({"group":action[0],"owner_confirmation_required":staged,"restored":!staged}))
}
pub fn config_snapshot_command(args: &[String]) -> Result<Value> {
    if rustix::process::geteuid().as_raw() != 0 {
        return Err(Error::Denied);
    }
    if args == ["save"] {
        save_config_snapshot()?;
        return Ok(json!({"saved":true}));
    }
    let snapshot = MaintenanceSnapshot::observe()?;
    let base = Path::new(BASE);
    let (dir, _lock) = open_dir(base, 0, false)?;
    let current = capture(base, &snapshot, 0, 986)?;
    let (slot, apply) = match args {
        [k] if k == "status" => (CURRENT, false),
        [k] if k == "undo-status" => (UNDO, false),
        [k, ..] if k == "restore" => (CURRENT, true),
        [k, ..] if k == "undo" => (UNDO, true),
        _ => return Err(Error::Invalid),
    };
    let bytes = read(&dir.join(slot), 0, LIMIT)?.ok_or(Error::Denied)?;
    let s = decode(&bytes, &current.owner)?;
    if !apply {
        return Ok(report(&s));
    }
    if args.len() < 2
        || !matches!(
            args[1].as_str(),
            "system" | "network" | "airsim" | "nas" | "forwarding"
        )
    {
        return Err(Error::Invalid);
    }
    if slot == CURRENT {
        save(&dir, UNDO, &current, 0)?;
    }
    snapshot.revalidate()?;
    restore(base, &s, &args[1..], 0, 986)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    fn sample() -> Snapshot {
        Snapshot {
            format: 1,
            owner: "same-device".into(),
            saved_at: 2,
            clients: 1,
            nas: 1,
            profiles: BTreeMap::from([(
                "one.nmconnection".into(),
                "[connection]\nuuid=one\n[security]\npsk=hidden-credential".into(),
            )]),
            gateways: [None, None],
            forwarding: None,
            preferences: Default::default(),
        }
    }
    fn fixture() -> (tempfile::TempDir, PathBuf, u32) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap();
        for name in ["system/app", "networkmanager", "core/state"] {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path.join(name))
                .unwrap();
        }
        (root, path, rustix::process::geteuid().as_raw())
    }
    #[test]
    fn bounded_private_atomic_and_same_owner() {
        let (_tmp, base, uid) = fixture();
        let (dir, _lock) = open_dir(&base, uid, true).unwrap();
        assert!(open_dir(&base, uid, true).is_err());
        let s = sample();
        save(&dir, CURRENT, &s, uid).unwrap();
        let path = dir.join(CURRENT);
        let mut bytes = read(&path, uid, LIMIT).unwrap().unwrap();
        assert!(decode(&bytes, "another").is_err());
        assert!(!report(&decode(&bytes, &s.owner).unwrap())
            .to_string()
            .contains("hidden"));
        bytes[90] ^= 1;
        assert!(decode(&bytes, &s.owner).is_err());
        fs::hard_link(&path, dir.join("another")).unwrap();
        assert!(save(&dir, CURRENT, &s, uid).is_err());
        assert!(read(&path, uid, LIMIT).is_err());
    }
    #[test]
    fn selected_network_only_rejects_substitution_and_omits_usb() {
        let (_tmp, base, uid) = fixture();
        let s = sample();
        let dir = base.join("networkmanager");
        let dest = dir.join("one.nmconnection");
        let action = vec!["network".into(), "1".into()];
        replace(&dest, b"[connection]\nuuid=two", uid, PROFILE).unwrap();
        assert!(restore(&base, &s, &action, uid, uid).is_err());
        replace(&dest, b"[connection]\nuuid=one", uid, PROFILE).unwrap();
        restore(&base, &s, &action, uid, uid).unwrap();
        fs::write(dir.join("rustsimhub-usb.nmconnection"), b"reserved").unwrap();
        assert_eq!(network(&dir, uid).unwrap(), s.profiles);
        fs::remove_file(&dest).unwrap();
        symlink(dir.join("rustsimhub-usb.nmconnection"), &dest).unwrap();
        assert!(restore(&base, &s, &action, uid, uid).is_err());
        assert!(network(&dir, uid).is_err());
        assert_eq!(
            fs::read(dir.join("rustsimhub-usb.nmconnection")).unwrap(),
            b"reserved"
        );
    }
    #[test]
    fn pairing_only_restores_rate_not_replaced_or_revoked_secrets() {
        let (_tmp, base, uid) = fixture();
        let mut s = sample();
        let path = base.join("core/state/airsim.json");
        let mut v = json!({"format":1,"pcm_rate":16000,"enabled":true,"gateway":{"agent_id":"one","pairings":[{"id":"stable","secret":"old_secret"}]}});
        replace(&path, &encoded(&v).unwrap(), uid, 4096).unwrap();
        s.gateways[0] = Some(load_gateway(&path, uid).unwrap().unwrap().0);
        assert!(!String::from_utf8_lossy(&encode(&s).unwrap()).contains("old_secret"));
        v["pcm_rate"] = json!(8000);
        v["enabled"] = json!(false);
        v["gateway"]["pairings"][0]["secret"] = json!("new_secret");
        replace(&path, &encoded(&v).unwrap(), uid, 4096).unwrap();
        restore(&base, &s, &["airsim".into()], uid, uid).unwrap();
        v["pcm_rate"] = json!(16000);
        assert_eq!(load_gateway(&path, uid).unwrap().unwrap().1, v);
        v["gateway"]["pairings"] = json!([]);
        replace(&path, &encoded(&v).unwrap(), uid, 4096).unwrap();
        assert!(restore(&base, &s, &["airsim".into()], uid, uid).is_err());
        restore(&base, &s, &["system".into()], uid, uid).unwrap();
        assert!(read(&base.join("core/state").join(PREF), uid, 1023)
            .unwrap()
            .is_some());
    }

    #[test]
    fn config_snapshot_keeps_writer_fence_and_omits_pairing_keys() {
        use crate::admission::tests::{fixture as system_fixture, snapshot};
        use std::os::unix::fs::PermissionsExt;
        let root = system_fixture(Mode::Forwarding, true);
        let uid = rustix::process::geteuid().as_raw();
        let base = root.path().join("var/lib/rustsimhub/rustsimhub-v1");
        for name in ["system/app", "networkmanager"] {
            let path = base.join(name);
            fs::create_dir_all(&path).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let state = base.join("core/state");
        let store = rustsimhub_storage::Store::open(&state).unwrap();
        let h = store.handle();
        h.bind_identity([14; 32]).unwrap();
        h.bootstrap_owner([17; 32]).unwrap();
        drop(h);
        drop(store);
        let guard = snapshot(root.path());
        let (dir, _lock) = open_dir(&base, uid, true).unwrap();
        let captured = capture(&base, &guard, uid, uid).unwrap();
        save(&dir, CURRENT, &captured, uid).unwrap();
        let bytes = read(&dir.join(CURRENT), uid, LIMIT).unwrap().unwrap();
        let decoded = decode(&bytes, &captured.owner).unwrap();
        assert_eq!(report(&decoded)["forwarding_rules"], 0);
        assert!(!String::from_utf8_lossy(&bytes).contains("public_key"));
        guard.revalidate().unwrap();
        assert!(rustsimhub_storage::Store::open(&state).is_err());
    }
}
