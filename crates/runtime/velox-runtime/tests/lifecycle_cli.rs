#![cfg(all(target_os = "linux", target_has_atomic = "64"))]

use std::process::Command;

#[test]
fn missing_required_ring_fails_without_reporting_ready() {
    let prefix = env!("CARGO_MANIFEST_DIR");
    let name = format!("/velox-lifecycle-missing-{}", std::process::id());
    let canonical = format!("{prefix}/../../../canonical_model/signals.yaml");
    let output = Command::new(env!("CARGO_BIN_EXE_velox_runtime"))
        .args(["diag", &name, &canonical, "1", "50", "/tmp", "/tmp"])
        .output()
        .expect("start the offline observer");
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).expect("diagnostics are UTF-8");
    let states: Vec<_> = stderr
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["kind"] == "service_lifecycle")
        .map(|event| event["state"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(states, ["STARTING", "FAILED"]);
    assert!(stderr.contains("required shared-memory dependency unavailable after three retries"));
}
