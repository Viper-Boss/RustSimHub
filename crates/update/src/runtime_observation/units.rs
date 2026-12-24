// SPDX-License-Identifier: AGPL-3.0-only
use super::{Result, ROLES};
use crate::{admission::MaintenanceSnapshot, Error};
use std::collections::BTreeMap;

pub(crate) const PROPERTIES: [&str; 9] = [
    "Id",
    "LoadState",
    "ActiveState",
    "SubState",
    "MainPID",
    "User",
    "ControlGroup",
    "NeedDaemonReload",
    "InvocationID",
];
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unit {
    pub(super) index: usize,
    pub(super) pid: u32,
    pub(super) active: bool,
    pub(super) stopped: bool,
    pub(super) cgroup: String,
    invocation: String,
    state: String,
    sub_state: String,
}
pub(super) fn observe() -> Result<Vec<Unit>> {
    // One manager query per sample keeps all four roles close in time.
    // The original age budget and all per-role checks remain mandatory.
    parse_group(&MaintenanceSnapshot::runtime_units(None)?)
}
fn parse_group(bytes: &[u8]) -> Result<Vec<Unit>> {
    let text = std::str::from_utf8(bytes).map_err(|_| Error::Invalid)?;
    let rows = text
        .trim_end_matches('\n')
        .split("\n\n")
        .collect::<Vec<_>>();
    if rows.len() != ROLES.len() {
        return Err(Error::Invalid);
    }
    rows.iter()
        .enumerate()
        .map(|(i, block)| parse(i, block.as_bytes()))
        .collect()
}
pub(super) fn parse(index: usize, bytes: &[u8]) -> Result<Unit> {
    if bytes.len() > 4096 {
        return Err(Error::Invalid);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Error::Invalid)?;
    let mut values = BTreeMap::new();
    for line in text.lines() {
        let (key, value) = line.split_once('=').ok_or(Error::Invalid)?;
        if !PROPERTIES.contains(&key) || values.insert(key, value).is_some() {
            return Err(Error::Invalid);
        }
    }
    let (unit, _, user, uid) = *ROLES.get(index).ok_or(Error::Invalid)?;
    if values.len() != PROPERTIES.len()
        || values["Id"] != unit
        || values["LoadState"] != "loaded"
        || values["NeedDaemonReload"] != "no"
        || (values["User"] != user && values["User"] != uid.to_string())
    {
        return Err(Error::Denied);
    }
    let pid = values["MainPID"]
        .parse::<u32>()
        .map_err(|_| Error::Invalid)?;
    if values["MainPID"] != pid.to_string() {
        return Err(Error::Invalid);
    }
    let active = values["ActiveState"] == "active" && values["SubState"] == "running" && pid != 0;
    let stopped = values["ActiveState"] == "inactive" && values["SubState"] == "dead" && pid == 0;
    if (!active && index != 3) || (pid != 0 && !active) {
        return Err(Error::Integrity);
    }
    if !active
        && !stopped
        && !matches!(
            (values["ActiveState"], values["SubState"]),
            ("failed", "failed")
                | ("activating", "start")
                | ("activating", "start-pre")
                | ("deactivating", "stop")
                | ("deactivating", "stop-post")
        )
    {
        return Err(Error::Integrity);
    }
    let cgroup = values["ControlGroup"];
    let expected = format!("/system.slice/{unit}");
    if (active && cgroup != expected) || (!active && !cgroup.is_empty() && cgroup != expected) {
        return Err(Error::Integrity);
    }
    let invocation = values["InvocationID"];
    if (active && invocation.len() != 32)
        || (!invocation.is_empty()
            && (invocation.len() != 32 || !invocation.bytes().all(|c| c.is_ascii_hexdigit())))
    {
        return Err(Error::Invalid);
    }
    Ok(Unit {
        index,
        pid,
        active,
        stopped,
        cgroup: expected,
        invocation: invocation.into(),
        state: values["ActiveState"].into(),
        sub_state: values["SubState"].into(),
    })
}

#[cfg(test)]
mod group_tests {
    use super::*;
    #[test]
    fn one_complete_ordered_group_only() {
        let mut rows=ROLES.iter().enumerate().map(|(i,(id,_,user,_))|format!("Id={id}\nLoadState=loaded\nActiveState=active\nSubState=running\nMainPID={}\nUser={user}\nControlGroup=/system.slice/{id}\nNeedDaemonReload=no\nInvocationID={:032x}",i+1,i+1)).collect::<Vec<_>>();
        let check = |v: &[String]| parse_group(v.join("\n\n").as_bytes());
        assert_eq!(check(&rows).unwrap().len(), 4);
        assert!(check(&rows[..3]).is_err());
        rows.swap(1, 2);
        assert!(check(&rows).is_err());
        rows.swap(1, 2);
        rows[3] = rows[0].clone();
        assert!(check(&rows).is_err());
    }
}
