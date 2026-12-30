//! The public host receiver consumes the same files as the fixture builder.
use serde_json::Value;
use std::io::ErrorKind;
use velox_runtime::measurement::measurement_replay;

const YAML: &str = include_str!("../../../../canonical_model/signals.yaml");
const WITHDRAWAL: &[u8] = include_bytes!("../../../../tests/embedded/withdrawal.jsonl");
const RESTART: &[u8] = include_bytes!("../../../../tests/embedded/restart.jsonl");

fn trace(bytes: &[u8]) -> Vec<Value> {
    let out = measurement_replay(YAML, bytes).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn withdrawal_clears_the_candidate_and_restarts_recovery() {
    let rows = trace(WITHDRAWAL);
    assert_eq!(rows.len(), 7);
    let views: Vec<_> = rows.iter().map(|r| &r["views"]["7/GroundSpeed"]).collect();
    assert_eq!(views[2]["value"], 12.5);
    assert_eq!(views[2]["accuracy"]["deviation"], 0.3);
    assert_eq!(views[3]["reason"], "temporarily_unavailable");
    assert!(views[3..6].iter().all(|v| v["value"].is_null()));
    assert_eq!(views[6]["value"], 12.5);
}

#[test]
fn a_duplicate_can_arrive_after_expiry() {
    let rows = trace(RESTART);
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[4]["input"]["reason"], "old_generation");
    assert_eq!(rows[7]["views"]["7/front_left"]["value"], 8.0);
    assert_eq!(rows[8]["input"]["reason"], "duplicate");
    let view = &rows[8]["views"]["7/front_left"];
    assert_eq!(view["reason"], "expired");
    assert!(view["value"].is_null());
}

#[test]
fn empty_input_reports_a_missing_manifest() {
    for input in ["", "\n\n"] {
        let error = measurement_replay(YAML, input.as_bytes()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Other);
        assert_eq!(error.to_string(), r#""no measurement manifest""#);
    }
}

#[test]
fn unknown_channel_reports_an_unbound_stream() {
    let mut lines = include_str!("../../../../examples/measurement-replay.jsonl").lines();
    let manifest = lines.next().unwrap();
    let mut event: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    event["sample"]["channel"] = "unknown_channel".into();
    let input = format!("{manifest}\n{event}\n");
    let error = measurement_replay(YAML, input.as_bytes()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert_eq!(error.to_string(), r#""unbound source or channel""#);
}

#[test]
fn invalid_suffix_returns_no_trace() {
    let mut data = WITHDRAWAL.to_vec();
    data.extend_from_slice(b"{");
    assert!(measurement_replay(YAML, &data).is_err());
}

#[test]
fn additional_wheel_sessions_preserve_the_active_trace() {
    let input = include_str!("../../../../examples/measurement-replay.jsonl");
    let expected = measurement_replay(YAML, input.as_bytes()).unwrap();
    let (header, events) = input.split_once('\n').unwrap();
    let mut manifest: Value = serde_json::from_str(header).unwrap();
    for generation in 2..=32 {
        let mut session = manifest["sessions"][0].clone();
        session["session_id"] = format!("S{generation:02}").into();
        session["generation"] = generation.into();
        manifest["sessions"].as_array_mut().unwrap().push(session);
        if matches!(generation, 8 | 32) {
            let replay = format!("{manifest}\n{events}");
            assert_eq!(
                measurement_replay(YAML, replay.as_bytes()).unwrap(),
                expected
            );
        }
    }
}

#[test]
fn invalid_sessions_take_precedence_over_invalid_yaml() {
    let input = include_str!("../../../../examples/measurement-replay.jsonl");
    let (header, events) = input.split_once('\n').unwrap();
    let mut manifest: Value = serde_json::from_str(header).unwrap();
    manifest["sessions"] = serde_json::json!([]);
    let replay = format!("{manifest}\n{events}");
    let error = measurement_replay("[", replay.as_bytes()).unwrap_err();
    assert_eq!(error.to_string(), r#""invalid session count""#);
}
