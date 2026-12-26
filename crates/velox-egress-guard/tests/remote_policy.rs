use serde_json::json;
use velox_egress_guard::{evaluate_remote_egress, MAX_ENVELOPE_BYTES};

fn envelope(trusted: bool) -> String {
    json!({
        "transport_mode": "listen_only",
        "privacy": {"scrubbed": true},
        "time": {"time_trusted": trusted, "ts_utc": null},
        "checksum_sha256": "c".repeat(64),
        "value": 12
    })
    .to_string()
}

#[test]
fn only_bounded_concrete_lab_subjects_are_allowed() {
    let body = envelope(true);
    let allow = |key: &str| evaluate_remote_egress(key, body.as_bytes()).allow;
    for key in [
        "telemetry.speed",
        "telemetry/wheel/left_1",
        "audit/rule-v2",
        "audit.health",
    ] {
        assert!(allow(key), "{key}");
    }
    let exact = format!("telemetry/{}", "a".repeat(246));
    assert!(allow(&exact));
    for key in [
        &format!("{exact}b")[..],
        "telemetry",
        "telemetry/",
        "audit.",
        "/audit/ok",
        "telemetry//speed",
        "telemetry/../sample",
        "audit/.sample",
        "telemetry/*",
        "TELEMETRY/speed",
        "other/speed",
        "telemetryx/speed",
        "telemetry/key%2Fname",
        "telemetry/온도",
        "telemetry/foo\u{7f}",
        "audit/private_key",
        "telemetry/VIN",
        "telemetry/velox/batch/v1",
        "telemetry/local-time",
    ] {
        let decision = evaluate_remote_egress(key, body.as_bytes());
        assert!(!decision.allow, "{key}");
        assert_eq!(decision.reason, "FORBIDDEN_KEY", "{key}");
    }
}

#[test]
fn private_field_spellings_are_blocked_before_admission() {
    let mut value: serde_json::Value = serde_json::from_str(&envelope(true)).unwrap();
    for name in [
        "rawCAN",
        "raw-frame",
        "canId",
        "busSrc",
        "vinPlain",
        "privateKey",
        "OEM_key",
    ] {
        value["items"] = json!([{(name): 0}]);
        let result = evaluate_remote_egress("telemetry/test", &serde_json::to_vec(&value).unwrap());
        assert_eq!(result.reason, "FORBIDDEN_PAYLOAD_FIELD", "{name}");
        let key = format!("audit/{name}");
        assert_eq!(
            evaluate_remote_egress(&key, envelope(true).as_bytes()).reason,
            "FORBIDDEN_KEY"
        );
    }
}

#[test]
fn duplicate_decoded_names_are_invalid_in_every_object_scope() {
    let body = envelope(true);
    for input in [
        body.replacen('{', r#"{"value":12,"#, 1),
        body.replace(r#""scrubbed":true"#, r#""scrubbed":true,"scrubbed":true"#),
        body.replace(
            r#""time_trusted":true"#,
            r#""time_trusted":false,"time_tr\u0075sted":true"#,
        ),
        body.replace("12", r#"[{"a":1,"\u0061":2}]"#),
        format!("{body}{{}}"),
    ] {
        let result = evaluate_remote_egress("telemetry/test", input.as_bytes());
        assert!(!result.allow);
        assert_eq!(result.reason, "INVALID_JSON");
    }
    let distinct = body.replace("12", r#"[{"a":1},{"a":2}]"#);
    assert!(evaluate_remote_egress("telemetry/test", distinct.as_bytes()).allow);
}

#[test]
fn remote_approval_requires_the_observations_own_time_trust() {
    let result = evaluate_remote_egress("telemetry/test", envelope(false).as_bytes());
    assert!(!result.allow);
    assert_eq!(result.reason, "UNTRUSTED_TIME");
}

#[test]
fn byte_budget_applies_before_parsing_and_includes_whitespace() {
    let mut input = envelope(true).into_bytes();
    input.resize(MAX_ENVELOPE_BYTES, b' ');
    assert!(evaluate_remote_egress("telemetry/test", &input).allow);
    input.push(b' ');
    assert_eq!(
        evaluate_remote_egress("telemetry/test", &input).reason,
        "INVALID_PAYLOAD_SIZE"
    );
}
