// SPDX-License-Identifier: AGPL-3.0-only
//! Fixed, read-only projection for the paired USB host.
use serde_json::{json, Value};
use std::{fs::File, io::Read, net::IpAddr};

fn selected_epoch() -> Option<u64> {
    let file = File::open("/opt/rustsimhub/selected/manifest.json").ok()?;
    let value: Value = serde_json::from_reader(file.take(16_384)).ok()?;
    value["epoch"].as_u64()
}

fn fields(value: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|key| {
                value
                    .get(key)
                    .filter(|value| !value.is_null())
                    .map(|value| ((*key).to_owned(), value.clone()))
            })
            .collect(),
    )
}

fn addresses(device: &Value, family: &str) -> Vec<IpAddr> {
    device[family]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|address| address.split('/').next()?.parse().ok())
        .take(4)
        .collect()
}

fn project(system: &Value, network: &Value, epoch: Option<u64>) -> Value {
    let devices = network["devices"].as_array().into_iter().flatten();
    let wifi = devices
        .clone()
        .find(|device| device["kind"] == "wifi" && device["device"] == "wlan0");
    let radio_device = devices
        .filter(|device| device["kind"] == "cellular")
        .max_by_key(|device| {
            device["state"]
                .as_str()
                .is_some_and(|state| state.starts_with("100 "))
        });
    let cellular = &network["cellular"];
    let mut wifi_status = system["wifi"].clone();
    if let (Some(value), Some(device)) = (wifi_status.as_object_mut(), wifi) {
        if value.get("connected") == Some(&Value::Bool(true)) {
            value.insert("ipv6".into(), json!(addresses(device, "ipv6")));
        }
    }
    json!({
        "schema": 1,
        "firmware_epoch": epoch,
        "system": fields(system, &[
            "firmware_version", "os", "kernel", "cpu_cores", "cpu_busy_ticks", "cpu_total_ticks",
            "load_1m", "memory_total_bytes", "memory_available_bytes", "storage_total_bytes",
            "storage_free_bytes", "data_storage_total_bytes", "data_storage_free_bytes",
            "temperature_c", "uptime_seconds",
        ]),
        "wifi": wifi_status,
        "cellular": (cellular["available"] == true).then(|| json!({
            "radio": fields(cellular, &["operator", "operator_code", "registration", "state", "signal_percent"]),
            "signal": fields(&cellular["serving_cell"], &["technology", "rsrp", "rsrq", "sinr", "rssi"]),
            "usage": fields(&network["usage"], &["total_bytes", "period_start", "period_end", "uncertain"]),
        })),
        "mobile_data": radio_device.map(|device| json!({
            "connected": device["state"].as_str().map(|state| state.starts_with("100 ")),
            "ipv4": addresses(device, "ipv4"),
            "ipv6": addresses(device, "ipv6"),
        })),
        "sms_storage": fields(&network["sms_storage"], &["used_slots", "total_slots"]),
    })
}

pub(super) fn snapshot() -> Value {
    project(
        &super::system_status::snapshot(),
        &super::network_diagnostics::snapshot().unwrap_or(Value::Null),
        selected_epoch(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_only_device_facts_and_preserves_missing_values() {
        let system = json!({"cpu_cores":4,"temperature_c":0,"wifi":{"interface":"wlan0","connected":true,"ipv4":"192.0.2.8"}});
        let network = json!({
            "devices":[{"kind":"wifi","device":"wlan0","ipv6":["2001:db8::8/64","invalid"],"connection_uuid":"private"},
                       {"kind":"cellular","state":"100 (connected)","ipv4":["198.51.100.8/24"],"dns_ipv4":["9.9.9.9"]}],
            "cellular":{"available":true,"operator":"Example","imsi":"private","serving_cell":{"rsrp":-91,"cell_id":"private"}},
            "usage":{"total_bytes":0,"uncertain":false},"boot_id":"private",
        });
        let result = project(&system, &network, Some(139));
        assert_eq!(result["firmware_epoch"], 139);
        assert_eq!(result["system"]["temperature_c"], 0);
        assert_eq!(result["wifi"]["ipv6"], json!(["2001:db8::8"]));
        assert_eq!(result["cellular"]["signal"]["rsrp"], -91);
        assert_eq!(result["cellular"]["usage"]["total_bytes"], 0);
        assert_eq!(result["mobile_data"]["connected"], true);
        assert!(!result.to_string().contains("private"));
        let missing = project(&Value::Null, &Value::Null, None);
        for key in ["wifi", "cellular", "mobile_data", "firmware_epoch"] {
            assert!(missing[key].is_null());
        }
    }
}
