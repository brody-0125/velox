#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub mod quality;
mod yaml;
pub use yaml::{parse_config_yaml, read_config_yaml, MAX_YAML_BYTES};

const FORBIDDEN: &[&str] = &[
    "platform",
    "platforms",
    "candidate",
    "candidates",
    "dbc",
    "dbc_file",
    "can_id",
    "bus_src",
    "is_fd",
    "override",
    "overrides",
    "raw_frame",
    "header",
    "oem",
    "oem_key",
    "make",
    "model",
    "trim",
    "vss_path",
    "vss_unit",
    "vss_release",
    "kuksa",
];
const VALUE_TYPES: &[&str] = &["float32", "float64", "int32", "int64", "uint32", "bool"];
const OBS_TIERS: &[&str] = &["DECLARED_ONLY", "OBSERVED_RX", "SPOT_CHECK_VERIFIED"];

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum CanonicalError {
    InvalidRoot,
    MissingVersion,
    InvalidTransportMode { found: String },
    ForbiddenCandidateKey { key: String },
    MissingSignalsArray,
    InvalidSignalSpec { signal: String, reason: String },
    DuplicateSignal { signal: String },
    SerializationFailed,
    InvalidYaml { reason: String },
}

impl std::fmt::Display for CanonicalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for CanonicalError {}

fn scan(value: &Value, prefix: &str, errors: &mut Vec<CanonicalError>) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                let p = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                if FORBIDDEN.contains(&k.to_ascii_lowercase().as_str()) {
                    errors.push(CanonicalError::ForbiddenCandidateKey { key: p.clone() });
                }
                scan(v, &p, errors);
            }
        }
        Value::Array(seq) => {
            for (i, v) in seq.iter().enumerate() {
                scan(v, &format!("{prefix}[{i}]"), errors);
            }
        }
        _ => {}
    }
}

fn nonempty(v: Option<&Value>) -> bool {
    v.and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}
fn snake_case(s: &str) -> bool {
    let mut it = s.chars();
    it.next().is_some_and(|c| c.is_ascii_lowercase())
        && it.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}
pub fn validate_canonical_model(doc: &Value) -> Result<(), Vec<CanonicalError>> {
    let Some(root) = doc.as_object() else {
        return Err(vec![CanonicalError::InvalidRoot]);
    };
    let mut errors = Vec::new();
    scan(doc, "", &mut errors);
    if !nonempty(root.get("canonical_model_version")) {
        errors.push(CanonicalError::MissingVersion);
    }
    let mode = root
        .get("transport_mode")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if mode != "listen_only" {
        errors.push(CanonicalError::InvalidTransportMode {
            found: mode.to_owned(),
        });
    }
    let Some(signals) = root
        .get("signals")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
    else {
        errors.push(CanonicalError::MissingSignalsArray);
        return Err(errors);
    };
    let mut seen = HashSet::new();
    let mut ids = HashSet::new();
    let id_mode = signals.iter().any(|s| s.get("signal_id").is_some());
    if id_mode && !nonempty(root.get("signal_registry_version")) {
        errors.push(CanonicalError::InvalidSignalSpec {
            signal: "registry".into(),
            reason: "signal_registry_version required with numeric IDs".into(),
        });
    }
    for (i, sig) in signals.iter().enumerate() {
        let name = sig
            .get("canon_signal")
            .and_then(Value::as_str)
            .unwrap_or("");
        let label = if name.is_empty() {
            format!("signals[{i}]")
        } else {
            name.to_owned()
        };
        let mut reasons = Vec::new();
        if !sig.is_object() {
            reasons.push("not a mapping");
        }
        if id_mode
            && !sig
                .get("signal_id")
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .is_some_and(|v| v > 0 && ids.insert(v))
        {
            reasons.push("invalid, missing or duplicate signal_id");
        }
        if !snake_case(name) {
            reasons.push("canon_signal must be snake_case");
        } else if !seen.insert(name) {
            errors.push(CanonicalError::DuplicateSignal {
                signal: label.clone(),
            });
        }
        if !nonempty(sig.get("unit")) {
            reasons.push("missing unit");
        }
        if !sig
            .get("value_type")
            .and_then(Value::as_str)
            .is_some_and(|t| VALUE_TYPES.contains(&t))
        {
            reasons.push("invalid value_type");
        }
        let valid_range = sig
            .get("valid_range")
            .and_then(Value::as_array)
            .filter(|a| a.len() == 2)
            .and_then(|a| Some((a[0].as_f64()?, a[1].as_f64()?)))
            .is_some_and(|(a, b)| a.is_finite() && b.is_finite() && a < b);
        if !valid_range {
            reasons.push("invalid range");
        }
        if !sig
            .get("default_ttl_ms")
            .and_then(Value::as_u64)
            .is_some_and(|v| v > 0)
        {
            reasons.push("default_ttl_ms must be a positive integer");
        }
        if sig.get("sentinel_policy").and_then(Value::as_str) != Some("reject_to_invalid") {
            reasons.push("invalid sentinel policy");
        }
        if !sig
            .get("obs_tier_floor")
            .and_then(Value::as_str)
            .is_some_and(|v| OBS_TIERS.contains(&v))
        {
            reasons.push("invalid observation tier");
        }
        if !nonempty(sig.get("certification_basis")) {
            reasons.push("missing certification_basis");
        }
        errors.extend(
            reasons
                .into_iter()
                .map(|r| CanonicalError::InvalidSignalSpec {
                    signal: label.clone(),
                    reason: r.to_owned(),
                }),
        );
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Parse YAML into the same canonical validation path used by JSON inputs.
pub fn validate_yaml(input: &str) -> Result<Value, Vec<CanonicalError>> {
    let doc: Value = parse_config_yaml(input).map_err(|err| vec![err])?;
    validate_canonical_model(&doc)?;
    Ok(doc)
}

/// Validate before normalizing so a forbidden key cannot vanish while building an artifact.
pub fn build_artifact_with_sha256(doc: &Value) -> Result<(Vec<u8>, String), Vec<CanonicalError>> {
    validate_canonical_model(doc)?;
    let mut normalized = doc.clone();
    let Some(signals) = normalized.get_mut("signals").and_then(Value::as_array_mut) else {
        return Err(vec![CanonicalError::MissingSignalsArray]);
    };
    signals.sort_by(|a, b| a["canon_signal"].as_str().cmp(&b["canon_signal"].as_str()));
    let count = signals.len();
    normalized["signal_count"] = json!(count);
    let mut bytes = serde_json::to_vec_pretty(&normalized)
        .map_err(|_| vec![CanonicalError::SerializationFailed])?;
    bytes.push(b'\n');
    let digest = format!("{:x}", Sha256::digest(&bytes));
    Ok((bytes, digest))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn model() -> Value {
        json!({"canonical_model_version":"1","transport_mode":"listen_only","signals":[{
          "canon_signal":"vehicle_speed","unit":"m/s","value_type":"float64","valid_range":[0,100],
          "default_ttl_ms":100,"sentinel_policy":"reject_to_invalid",
          "obs_tier_floor":"DECLARED_ONLY","certification_basis":"synthetic fixture"
        }]})
    }
    #[test]
    fn valid() {
        assert!(validate_canonical_model(&model()).is_ok());
    }
    #[test]
    fn yaml_uses_same_contract() {
        let yaml = r#"
canonical_model_version: "1"
transport_mode: listen_only
signals:
  - canon_signal: vehicle_speed
    unit: m/s
    value_type: float64
    valid_range: [0, 100]
    default_ttl_ms: 100
    sentinel_policy: reject_to_invalid
    obs_tier_floor: DECLARED_ONLY
    certification_basis: synthetic fixture
"#;
        assert_eq!(validate_yaml(yaml).unwrap(), model());
        assert!(validate_yaml("transport_mode: [").is_err());
        assert!(validate_yaml("transport_mode: write").is_err());
    }
    #[test]
    fn rejects_nested_candidate() {
        let mut m = model();
        m["signals"][0]["metadata"] = json!({"CAN_ID":123});
        assert!(
            matches!(build_artifact_with_sha256(&m),Err(e) if e.iter().any(|x| matches!(x,CanonicalError::ForbiddenCandidateKey{..})))
        );
    }

    fn duplicate_name_error() -> CanonicalError {
        CanonicalError::DuplicateSignal {
            signal: "vehicle_speed".into(),
        }
    }

    fn invalid_range_error() -> CanonicalError {
        CanonicalError::InvalidSignalSpec {
            signal: "vehicle_speed".into(),
            reason: "invalid range".into(),
        }
    }

    #[test]
    fn rejects_duplicate_name_alone() {
        let mut m = model();
        let duplicate = m["signals"][0].clone();
        m["signals"].as_array_mut().unwrap().push(duplicate);
        assert_eq!(
            validate_canonical_model(&m),
            Err(vec![duplicate_name_error()])
        );
    }

    #[test]
    fn rejects_equal_or_reversed_range() {
        for range in [[5, 5], [6, 5]] {
            let mut m = model();
            m["signals"][0]["valid_range"] = json!(range);
            assert_eq!(
                validate_canonical_model(&m),
                Err(vec![invalid_range_error()]),
                "range {range:?}"
            );
        }
    }

    #[test]
    fn rejects_duplicate_and_invalid_range() {
        let mut m = model();
        let mut sig = m["signals"][0].clone();
        sig["valid_range"] = json!([5, 5]);
        m["signals"].as_array_mut().unwrap().push(sig);
        let errors = validate_canonical_model(&m).unwrap_err();
        assert_eq!(errors.len(), 2);
        assert!(errors.contains(&duplicate_name_error()));
        assert!(errors.contains(&invalid_range_error()));
    }

    #[test]
    fn deterministic_signal_order() {
        let mut m = model();
        let mut sig = m["signals"][0].clone();
        sig["canon_signal"] = json!("acceleration");
        m["signals"].as_array_mut().unwrap().push(sig);
        let a = build_artifact_with_sha256(&m).unwrap();
        m["signals"].as_array_mut().unwrap().reverse();
        assert_eq!(a, build_artifact_with_sha256(&m).unwrap());
    }
    #[test]
    fn rejects_external_projection_keys() {
        let mut m = model();
        m["signals"][0]["vss_path"] = json!("Vehicle.Speed");
        assert!(validate_canonical_model(&m).is_err());
    }
    #[test]
    fn numeric_registry_is_versioned_and_unique() {
        let mut m = model();
        m["signals"][0]["signal_id"] = json!(1);
        assert!(validate_canonical_model(&m).is_err());
        m["signal_registry_version"] = json!("1.0");
        assert!(validate_canonical_model(&m).is_ok());
        let mut other = m["signals"][0].clone();
        other["canon_signal"] = json!("another");
        m["signals"].as_array_mut().unwrap().push(other);
        assert!(validate_canonical_model(&m).is_err());
    }
    #[test]
    fn rejects_wrong_transport() {
        let mut m = model();
        m["transport_mode"] = json!("write");
        assert!(build_artifact_with_sha256(&m).is_err());
    }
}
