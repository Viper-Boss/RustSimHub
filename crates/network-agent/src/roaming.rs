// SPDX-License-Identifier: AGPL-3.0-only
//! Allow roaming on an existing, inactive ordinary-data NetworkManager profile.
use super::linux::{checked, command, publish, uptime_ms, Result, BASE, INPUT};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

const PERMIT: &str = "roaming-permit.json";
const NM: &str = "/usr/bin/nmcli";

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Permit {
    // A legacy UUID-only authorization cannot authorize a different APN.
    binding: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    request_id: String,
    boot_id: String,
    expires_uptime_ms: u64,
    version: String,
    enabled: bool,
}

struct Profile {
    uuid: String,
    apn: String,
    home_only: bool,
}

impl Profile {
    fn matches(&self, observed: &Self) -> bool {
        self.uuid == observed.uuid && self.apn == observed.apn
    }

    fn permit(&self, sim: &str) -> Permit {
        Permit {
            binding: self.version(sim),
        }
    }

    fn version(&self, sim: &str) -> String {
        let binding = format!("{}:{}:{}", self.uuid, self.apn, sim);
        format!("{:x}", Sha256::digest(binding))
    }
}

enum Eligibility {
    Ready(Profile),
    Unavailable(&'static str),
}

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn profile() -> Result<Eligibility> {
    inspect(|args| command(NM, args, None))
}

fn inspect(mut read: impl FnMut(&[&str]) -> Result<String>) -> Result<Eligibility> {
    use Eligibility::{Ready, Unavailable};
    let listing = read(&["-t", "-f", "UUID,TYPE,ACTIVE", "connection", "show"])?;
    let mut candidate = None;
    let mut count = 0;
    for row in listing.lines() {
        let mut fields = row.split(':');
        let id = fields.next().unwrap_or_default();
        if fields.next() != Some("gsm") {
            continue;
        }
        count += 1;
        if !uuid(id) || count > crate::mobile_data::MAX_SAVED_GSM {
            return Ok(Unavailable("无法核对蜂窝配置列表"));
        }
        // Never edit a profile while another bearer is active.
        if fields.next() != Some("no") || fields.next().is_some() {
            return Ok(Unavailable("蜂窝连接正在使用或状态不明，暂不修改漫游设置"));
        }
        let show = read(&[
            "-g",
            "gsm.apn,gsm.auto-config,connection.autoconnect,gsm.home-only,connection.id",
            "connection",
            "show",
            "uuid",
            id,
        ])?;
        let mut values = show.lines();
        let apn = values.next().unwrap_or_default();
        if crate::mobile_data::special_apn(apn) {
            continue;
        }
        if candidate.is_some() {
            return Ok(Unavailable("发现多份普通蜂窝配置，无法确定要修改哪一份"));
        }
        if apn.is_empty()
            || apn == "--"
            || apn.len() > 100
            || !apn
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
            || values.next() != Some("no")
        {
            return Ok(Unavailable("普通蜂窝配置需要明确指定数据 APN"));
        }
        if values.next() != Some("no") {
            return Ok(Unavailable("请先关闭普通蜂窝配置的自动连接"));
        }
        let home_only = match values.next() {
            Some("yes") => true,
            Some("no") => false,
            _ => return Ok(Unavailable("无法读取蜂窝配置的漫游限制")),
        };
        // A persistent NM edit must never save the temporary data fallback.
        if matches!(
            values.next(),
            None | Some("" | "--" | crate::mobile_data::TEMP_PROFILE_NAME)
        ) || values.next().is_some()
        {
            return Ok(Unavailable(
                "漫游设置需要已保存的普通蜂窝配置，不能使用临时连接",
            ));
        }
        candidate = Some(Profile {
            uuid: id.into(),
            apn: apn.into(),
            home_only,
        });
    }
    Ok(match candidate {
        Some(p) => Ready(p),
        None => Unavailable("未保存普通蜂窝数据配置。请先配置数据 APN 并关闭自动连接"),
    })
}

fn apply(profile: &Profile, enabled: bool) -> Result<()> {
    let Eligibility::Ready(current) = crate::roaming::profile()? else {
        return Err("data profile no longer eligible".into());
    };
    if !profile.matches(&current) {
        return Err("data profile changed".into());
    }
    if current.home_only == enabled {
        command(
            NM,
            &[
                "-w",
                "3",
                "connection",
                "modify",
                "uuid",
                &profile.uuid,
                "gsm.home-only",
                if enabled { "no" } else { "yes" },
            ],
            None,
        )?;
    }
    match crate::roaming::profile()? {
        Eligibility::Ready(after) if profile.matches(&after) && after.home_only != enabled => {
            Ok(())
        }
        _ => Err("roaming setting could not be verified".into()),
    }
}

pub(crate) struct Monitor {
    updated: Option<Instant>,
    observed_sim: String,
    last_request: String,
    result: Option<bool>,
    status: Value,
}
impl Monitor {
    pub(crate) fn new() -> Self {
        Self {
            updated: None,
            observed_sim: String::new(),
            last_request: String::new(),
            result: None,
            status: json!({"available":false}),
        }
    }
    pub(crate) fn pending(&self, boot: &str) -> Option<Request> {
        let path = Path::new(INPUT).join("roaming.json");
        checked(&path, 986, 0o640)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .filter(|r: &Request| {
                uuid(&r.request_id)
                    && r.request_id != self.last_request
                    && r.boot_id == boot
                    && uptime_ms()
                        .is_ok_and(|n| n < r.expires_uptime_ms && r.expires_uptime_ms - n <= 15000)
            })
    }
    fn fresh(&self, sim: &str) -> bool {
        self.observed_sim == sim
            && self
                .updated
                .is_some_and(|v| v.elapsed() < Duration::from_secs(10))
    }
    pub(crate) fn tick(&mut self, sim: &str, request: Option<Request>) -> Value {
        if request.is_none() && self.fresh(sim) {
            return self.status.clone();
        }
        self.observed_sim = sim.to_owned();
        self.updated = Some(Instant::now());
        self.status = self
            .update(sim, request.as_ref())
            .unwrap_or_else(|_| json!({"available":false,"reason":"当前数据连接无法安全修改"}));
        if let Some(r) = request {
            self.last_request = r.request_id;
            self.result = Some(
                self.status["available"] == true
                    && self.status["enabled"] == r.enabled
                    && self.status["version"] == r.version,
            );
        }
        self.status["last_request_id"] = json!(self.last_request);
        self.status["applied"] = json!(self.result);
        self.status.clone()
    }
    fn update(&self, sim: &str, request: Option<&Request>) -> Result<Value> {
        // No connection profile is created by this feature.
        let mut p = match profile()? {
            Eligibility::Ready(p) => p,
            Eligibility::Unavailable(reason) => {
                let reason = if sim.is_empty() {
                    "SIM 状态暂不可用"
                } else {
                    reason
                };
                return Ok(json!({"available": false, "reason": reason}));
            }
        };
        let path = Path::new(BASE).join(PERMIT);
        let permit = p.permit(sim);
        let approved = checked(&path, 0, 0o600)
            .ok()
            .and_then(|raw| serde_json::from_slice::<Permit>(&raw).ok())
            .is_some_and(|saved| !sim.is_empty() && saved == permit);
        if !approved && !p.home_only {
            apply(&p, false)?;
            p.home_only = true;
        }
        if sim.is_empty() {
            return Ok(json!({"available":false,"reason":"SIM 状态暂不可用"}));
        }
        let version = p.version(sim);
        if let Some(r) = request.filter(|r| r.version == version) {
            apply(&p, r.enabled)?;
            if r.enabled {
                if let Err(error) = publish(BASE, PERMIT, &permit, 0o600) {
                    apply(&p, false)?;
                    return Err(error);
                }
            } else if path.try_exists()? {
                fs::remove_file(path)?;
            }
            p.home_only = !r.enabled;
        }
        Ok(json!({"available":true,"enabled":!p.home_only,"version":version}))
    }
}

#[cfg(test)]
#[path = "roaming_tests.rs"]
mod tests;
