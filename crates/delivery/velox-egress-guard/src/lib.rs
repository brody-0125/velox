#![forbid(unsafe_code)]
use serde_json::Value;
use sha2::{Digest, Sha256};
use velox_contracts::{parse_unique_json, validate_cross_rules, ContractError};

pub const MAX_ENVELOPE_BYTES: usize = 256 * 1024;
pub const MAX_KEY_BYTES: usize = 256;
pub const BATCH_SUBJECT: &str = "telemetry/velox/batch/v1";
pub const LOCAL_TIME_SUBJECT: &str = "telemetry/local-time";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Namespace {
    Telemetry,
    Audit,
}

/// Facts about a checked envelope. Local staging does not grant permission to offload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvelopeFacts {
    pub namespace: Namespace,
    pub time_trusted: bool,
}

impl EnvelopeFacts {
    pub fn require_remote(self) -> Result<(), &'static str> {
        self.time_trusted.then_some(()).ok_or("UNTRUSTED_TIME")
    }
}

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
    // Compare the same private names in snake_case, kebab-case and camelCase.
    key.split(['/', '.', ':']).any(|component| {
        let name: String = component
            .chars()
            .filter(|c| !matches!(c, '_' | '-'))
            .map(|c| c.to_ascii_lowercase())
            .collect();
        matches!(
            name.as_str(),
            "rawcan" | "rawframe" | "canid" | "bussrc" | "vinplain" | "vin" | "dbc" | "oemkey"
        ) || name.contains("privatekey")
    })
}
fn forbidden_fields(v: &Value) -> bool {
    match v {
        Value::Object(m) => m.iter().any(|(k, v)| forbidden(k) || forbidden_fields(v)),
        Value::Array(a) => a.iter().any(forbidden_fields),
        _ => false,
    }
}
fn namespace(key: &str) -> Option<Namespace> {
    if key.len() > MAX_KEY_BYTES || key == BATCH_SUBJECT || forbidden(key) {
        return None;
    }
    let (root, rest) = key.split_once(['/', '.'])?;
    if !rest.split(['/', '.']).all(|segment| {
        !segment.is_empty()
            && segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    }) {
        return None;
    }
    match root {
        "telemetry" => Some(Namespace::Telemetry),
        "audit" => Some(Namespace::Audit),
        _ => None,
    }
}

/// Producer helper. The checksum covers the compact, recursively key-sorted
/// JSON object, excluding only its top-level checksum. It authenticates no peer.
/// Never call this to repair a received envelope.
pub fn encode_envelope(value: &Value) -> Result<Vec<u8>, serde_json::Error> {
    let mut event = value.clone();
    let checksum = content_digest(&mut event)?;
    event["checksum_sha256"] = Value::String(checksum);
    serde_json::to_vec(&event)
}
fn content_digest(event: &mut Value) -> Result<String, serde_json::Error> {
    event
        .as_object_mut()
        .ok_or_else(|| serde_json::Error::io(std::io::ErrorKind::InvalidInput.into()))?
        .remove("checksum_sha256");
    event.sort_all_objects();
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(event)?)))
}

/// Check plaintext before staging. A boot-relative observation can stay local.
pub fn inspect_envelope(key: &str, raw_payload: &[u8]) -> Result<EnvelopeFacts, &'static str> {
    let namespace = namespace(key).ok_or("FORBIDDEN_KEY")?;
    if raw_payload.is_empty() || raw_payload.len() > MAX_ENVELOPE_BYTES {
        return Err("INVALID_PAYLOAD_SIZE");
    }
    let mut event = parse_unique_json(raw_payload).map_err(|_| "INVALID_JSON")?;
    if forbidden_fields(&event) {
        return Err("FORBIDDEN_PAYLOAD_FIELD");
    }
    if let Err(errors) = validate_cross_rules(&event) {
        if errors.contains(&ContractError::PrivacyNotScrubbed) {
            return Err("UNSCRUBBED_EVENT_BLOCKED");
        }
        if errors.contains(&ContractError::UntrustedTimeExposesUtc) {
            return Err("UNTRUSTED_UTC_BLOCKED");
        }
        return Err("INVALID_EVENT_CONTRACT");
    }
    let time_trusted = event["time"]["time_trusted"] == true;
    if key == LOCAL_TIME_SUBJECT && time_trusted {
        return Err("FORBIDDEN_KEY");
    }
    let claimed = event["checksum_sha256"].take();
    let actual = content_digest(&mut event).map_err(|_| "INVALID_JSON")?;
    if claimed != actual {
        return Err("CHECKSUM_MISMATCH");
    }
    Ok(EnvelopeFacts {
        namespace,
        time_trusted,
    })
}

/// Remote publishing additionally requires trust at observation time.
pub fn evaluate_remote_egress(key_expr: &str, raw_payload: &[u8]) -> EgressDecision {
    if let Err(reason) =
        inspect_envelope(key_expr, raw_payload).and_then(EnvelopeFacts::require_remote)
    {
        return deny(reason);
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
        json!({"transport_mode":"listen_only","privacy":{"scrubbed":true},"time":{"time_trusted":false,"ts_utc":null},"value":12})
    }
    fn decision(k: &str, v: &Value) -> EgressDecision {
        evaluate_remote_egress(k, &encode_envelope(v).unwrap())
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
        e["time"]["time_trusted"] = json!(true);
        assert!(decision("telemetry.speed", &e).allow);
        e["privacy"]["scrubbed"] = json!(false);
        assert_eq!(
            decision("telemetry.speed", &e).reason,
            "UNSCRUBBED_EVENT_BLOCKED"
        );
        assert!(!evaluate_remote_egress("telemetry.speed", b"garbage").allow);
    }
}
