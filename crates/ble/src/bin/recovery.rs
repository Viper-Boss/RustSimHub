// SPDX-License-Identifier: AGPL-3.0-only
#![forbid(unsafe_code)]
use std::{
    collections::HashSet,
    fs::OpenOptions,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
};
fn roles() -> Result<u32, &'static str> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open("/etc/passwd")
        .map_err(|_| "installation roles unavailable")?;
    let m = file
        .metadata()
        .map_err(|_| "installation roles unavailable")?;
    if !m.is_file() || m.uid() != 0 || m.mode() & 0o022 != 0 || m.nlink() != 1 || m.len() > 65536 {
        return Err("untrusted installation roles");
    }
    let mut text = String::new();
    file.take(65537)
        .read_to_string(&mut text)
        .map_err(|_| "installation roles unavailable")?;
    let uid = rustix::process::geteuid().as_raw();
    let gid = rustix::process::getegid().as_raw();
    let groups = rustix::process::getgroups().map_err(|_| "groups unavailable")?;
    parse_roles(&text, uid, gid, groups.iter().map(|g| g.as_raw()))
}
fn parse_roles(
    text: &str,
    uid: u32,
    gid: u32,
    mut groups: impl Iterator<Item = u32>,
) -> Result<u32, &'static str> {
    if text.len() > 65536 || text.lines().count() > 4096 {
        return Err("roles limit");
    }
    let mut core = None;
    let mut ble = None;
    let mut ids = HashSet::new();
    let mut duplicates = HashSet::new();
    for line in text.lines() {
        let c = line.split(':').collect::<Vec<_>>();
        if c.len() != 7 {
            return Err("invalid roles");
        };
        let uid = c[2].parse::<u32>().map_err(|_| "invalid UID")?;
        if !ids.insert(uid) {
            duplicates.insert(uid);
        }
        if c[0] == "rustsimhub-core" && core.replace(uid).is_some() {
            return Err("duplicate role");
        }
        if c[0] == "rustsimhub-ble" {
            let group = c[3].parse::<u32>().map_err(|_| "invalid GID")?;
            if ble.replace((uid, group)).is_some() {
                return Err("duplicate role");
            }
        }
    }
    let core = core.ok_or("missing Core")?;
    let (ble, ble_gid) = ble.ok_or("missing BLE")?;
    if [core, ble, ble_gid]
        .iter()
        .any(|&id| id == 0 || id == u32::MAX)
        || core == ble
        || duplicates.contains(&core)
        || duplicates.contains(&ble)
        || uid != ble
        || gid != ble_gid
        || groups.any(|group| group != ble_gid)
    {
        return Err("wrong installed identity");
    }
    Ok(core)
}
fn main() {
    if run().is_err() {
        eprintln!("explicit BLE recovery candidate stopped; cleanup may require inspection");
        std::process::exit(1)
    }
}
fn run() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().skip(1).collect::<Vec<_>>() != ["--serve-fixed-candidate"] {
        return Err("usage: --serve-fixed-candidate".into());
    }
    let core = roles()?;
    let mut domain = [0; 16];
    getrandom::fill(&mut domain)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async move {
        let revoked = rustsimhub_ble::product_host::installed_stop(core)
            .map_err(|_| "BLE activation unavailable")?;
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        let mut interrupt =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
        let stop = async {
            tokio::select! {_=term.recv()=>{},_=interrupt.recv()=>{},_=revoked=>{}}
        };
        tokio::pin!(stop);
        let connection = tokio::select! {
            biased;
            _ = &mut stop => return Ok(()),
            result = tokio::time::timeout(std::time::Duration::from_secs(5), zbus::Connection::system()) => result??,
        };
        let result = rustsimhub_ble::product_host::serve(connection, core, domain, stop).await;
        result.map_err(|_| "BLE recovery epoch ended".into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: &str =
        "rustsimhub-core:x:1001:2001::/:/bin/false\nrustsimhub-ble:x:1002:2002::/:/bin/false\n";

    #[test]
    fn fixed_candidate_requires_dedicated_uid_primary_group_and_no_other_groups() {
        let check = |text: &str, uid, gid, groups: &[u32]| {
            parse_roles(text, uid, gid, groups.iter().copied())
        };
        assert_eq!(check(ROLES, 1002, 2002, &[]), Ok(1001));
        assert_eq!(check(ROLES, 1002, 2002, &[2002]), Ok(1001));
        assert!(check(ROLES, 1001, 2002, &[]).is_err());
        assert!(check(ROLES, 1002, 2001, &[2002]).is_err());
        assert!(check(ROLES, 1002, 2002, &[2001]).is_err());
        assert!(check(&ROLES.replace("1002", "0"), 0, 2002, &[]).is_err());
        assert!(check(&ROLES.replace("2002", "0"), 1002, 0, &[]).is_err());
        assert!(check(&ROLES.replace("1002", "1001"), 1001, 2002, &[]).is_err());
        assert!(check(
            &format!("{ROLES}alias:x:1002:2020::/:/bin/false\n"),
            1002,
            2002,
            &[]
        )
        .is_err());
    }
}
