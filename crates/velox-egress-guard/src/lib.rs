#![forbid(unsafe_code)]
use serde_json::Value;
use velox_contracts::{validate_cross_rules, ContractError};

pub const MAX_ENVELOPE_BYTES: usize = 256 * 1024;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressDecision {
    pub allow: bool,
    pub reason: String,
}
fn deny(reason: &str) -> EgressDecision {
    EgressDecision {
        allow: false,
        reason: reason.into(),
    }
}
fn forbidden(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    let blocked = [
        "raw_can",
        "raw_frame",
        "can_id",
        "bus_src",
        "vin_plain",
        "vin",
        "private_key",
        "dbc",
        "oem_key",
    ];
    k.split(['/', '.', ':']).any(|s| blocked.contains(&s)) || k.contains("private_key")
}
fn forbidden_fields(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.iter().any(|(k, v)| forbidden(k) || forbidden_fields(v)),
        Value::Array(a) => a.iter().any(forbidden_fields),
        _ => false,
    }
}
/// Remote publishing accepts concrete, scrubbed event envelopes only.
/// Local canonical signal subjects and wildcard expressions are never forwarded.
pub fn evaluate_remote_egress(key_expr: &str, raw_payload: &[u8]) -> EgressDecision {
    if key_expr.is_empty()
        || key_expr.contains(['*', '?', '\0'])
        || key_expr.bytes().any(|b| b.is_ascii_whitespace())
        || forbidden(key_expr)
        || key_expr.to_ascii_lowercase().starts_with("velox/v1/canon/")
        || key_expr.to_ascii_lowercase().starts_with("sdv/v1/canon/")
    {
        return deny("FORBIDDEN_KEY");
    }
    if raw_payload.is_empty() || raw_payload.len() > MAX_ENVELOPE_BYTES {
        return deny("INVALID_PAYLOAD_SIZE");
    }
    let Ok(event) = serde_json::from_slice::<Value>(raw_payload) else {
        return deny("INVALID_JSON");
    };
    if forbidden_fields(&event) {
        return deny("FORBIDDEN_PAYLOAD_FIELD");
    }
    if let Err(errors) = validate_cross_rules(&event) {
        if errors.contains(&ContractError::PrivacyNotScrubbed) {
            return deny("UNSCRUBBED_EVENT_BLOCKED");
        }
        if errors.contains(&ContractError::UntrustedTimeExposesUtc) {
            return deny("UNTRUSTED_UTC_BLOCKED");
        }
        return deny("INVALID_EVENT_CONTRACT");
    }
    EgressDecision {
        allow: true,
        reason: "ALLOW".into(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn envelope() -> Value {
        json!({"transport_mode":"listen_only","privacy":{"scrubbed":true},"time":{"time_trusted":false,"ts_utc":null},"checksum_sha256":"b".repeat(64),"value":12})
    }
    fn decision(k: &str, v: &Value) -> EgressDecision {
        evaluate_remote_egress(k, &serde_json::to_vec(v).unwrap())
    }
    #[test]
    fn deny_local_and_raw_paths() {
        for k in [
            "velox/v1/canon/speed",
            "sdv/v1/canon/speed",
            "raw_can.0x123",
            "evt/*",
            "VIN_PLAIN",
            "",
        ] {
            assert!(!decision(k, &envelope()).allow);
        }
    }
    #[test]
    fn blocks_nested_private_values_and_untrusted_time() {
        let mut e = envelope();
        e["nested"] = json!([{"private_key":"fake"}]);
        assert_eq!(
            decision("telemetry.speed", &e).reason,
            "FORBIDDEN_PAYLOAD_FIELD"
        );
        e.as_object_mut().unwrap().remove("nested");
        e["time"]["ts_utc"] = json!(123);
        assert_eq!(
            decision("telemetry.speed", &e).reason,
            "UNTRUSTED_UTC_BLOCKED"
        );
    }
    #[test]
    fn scrubbed_only_and_valid_json() {
        let mut e = envelope();
        assert!(decision("telemetry.speed", &e).allow);
        e["privacy"]["scrubbed"] = json!(false);
        assert_eq!(
            decision("telemetry.speed", &e).reason,
            "UNSCRUBBED_EVENT_BLOCKED"
        );
        assert!(!evaluate_remote_egress("telemetry.speed", b"garbage").allow);
    }
}
