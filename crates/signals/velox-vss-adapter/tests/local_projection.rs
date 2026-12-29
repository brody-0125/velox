#![cfg(all(target_os = "linux", target_has_atomic = "64"))]
use std::{
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use velox_os_adapters::VehicleOsAdapter;
use velox_shm_ipc::{PosixSpmrMapping, TracedCanonicalFrame};

#[test]
fn real_posix_consumer_emits_local_json_and_refuses_reverse_mode() {
    let name = format!(
        "/velox-vss-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut producer = PosixSpmrMapping::create(&name, 8).unwrap();
    let now = VehicleOsAdapter::read_boottime_ns().unwrap();
    producer
        .push_frame(TracedCanonicalFrame::new_root(1, 1, now, 101, 10.0, 0, false).unwrap())
        .unwrap();
    let launch = |direction: &str| {
        Command::new(env!("CARGO_BIN_EXE_vss_adapter"))
            .arg(&name)
            .arg(root.join("canonical_model/signals.yaml"))
            .arg(root.join("adapters/vss/canonical_to_vss.yaml"))
            .args(["1", "2000"])
            .env("VELOX_VSS_DIRECTION", direction)
            .output()
            .unwrap()
    };
    let bad = launch("REVERSE");
    assert!(!bad.status.success());
    let good = launch("CANONICAL_TO_VSS_READ_ONLY");
    assert!(
        good.status.success(),
        "{}",
        String::from_utf8_lossy(&good.stderr)
    );
    let point: serde_json::Value = serde_json::from_slice(&good.stdout).unwrap();
    assert_eq!(point["vss_path"], "Vehicle.Speed");
    // Process launch may exceed the 100ms freshness budget on a loaded host.
    // A stale result must be null rather than misrepresenting the sample as fresh.
    if point["quality"] == "OK" {
        assert_eq!(point["value"], 36.0);
    } else {
        assert_eq!(point["quality"], "STALE");
        assert!(point["value"].is_null());
    }
    assert!(point.get("timestamp_utc").is_none());
    drop(producer);
    PosixSpmrMapping::unlink_after_shutdown(&name).unwrap();
}
