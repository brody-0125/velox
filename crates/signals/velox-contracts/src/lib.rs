#![forbid(unsafe_code)]
use serde::{Deserialize, Serialize};
use serde_json::Value;

mod unique_json;
pub use unique_json::parse_unique_json;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContractError {
    NotListenOnly,
    PrivacyNotScrubbed,
    UntrustedTimeExposesUtc,
    InvalidDcasQuality { quality: String },
    MissingChecksum,
    InvalidChecksum,
    InvalidTimeTrust,
}
impl std::fmt::Display for ContractError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for ContractError {}

/// Validate cross-field constraints of an event envelope. A formatted checksum is
/// not evidence that the payload bytes were authenticated; verify it separately.
pub fn validate_cross_rules(event: &Value) -> Result<(), Vec<ContractError>> {
    let mut errors = Vec::new();
    if event.get("transport_mode").and_then(Value::as_str) != Some("listen_only") {
        errors.push(ContractError::NotListenOnly);
    }
    match event.get("checksum_sha256").and_then(Value::as_str) {
        None | Some("") => errors.push(ContractError::MissingChecksum),
        Some(s) if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) => {
            errors.push(ContractError::InvalidChecksum)
        }
        _ => {}
    }
    if event.pointer("/privacy/scrubbed").and_then(Value::as_bool) != Some(true) {
        errors.push(ContractError::PrivacyNotScrubbed);
    }
    let time_trusted = event.pointer("/time/time_trusted").and_then(Value::as_bool);
    if time_trusted.is_none() {
        errors.push(ContractError::InvalidTimeTrust);
    }
    if time_trusted != Some(true) && event.pointer("/time/ts_utc").is_some_and(|v| !v.is_null()) {
        errors.push(ContractError::UntrustedTimeExposesUtc);
    }
    if let Some(q) = event.pointer("/dcas/signal_quality") {
        if !matches!(q.as_str(), Some("OK" | "STALE" | "INVALID")) {
            errors.push(ContractError::InvalidDcasQuality {
                quality: q.to_string(),
            });
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn valid() -> Value {
        json!({"transport_mode":"listen_only","checksum_sha256":"a".repeat(64),
        "privacy":{"scrubbed":true},"time":{"time_trusted":false,"ts_utc":null},"dcas":{"signal_quality":"STALE"}})
    }
    #[test]
    fn valid_untrusted_time_has_no_utc() {
        assert!(validate_cross_rules(&valid()).is_ok());
    }
    #[test]
    fn accumulates_failures() {
        let mut e = valid();
        e["privacy"]["scrubbed"] = json!(false);
        e["time"]["ts_utc"] = json!("2026-01-01");
        e["checksum_sha256"] = json!("xyz");
        e["dcas"]["signal_quality"] = json!(3);
        let r = validate_cross_rules(&e).unwrap_err();
        assert_eq!(r.len(), 4);
        assert!(r.contains(&ContractError::PrivacyNotScrubbed));
        assert!(r.contains(&ContractError::UntrustedTimeExposesUtc));
    }
    #[test]
    fn malformed_time_not_a_pass() {
        let mut e = valid();
        e["time"]["time_trusted"] = json!("true");
        assert!(validate_cross_rules(&e)
            .unwrap_err()
            .contains(&ContractError::InvalidTimeTrust));
    }
}
