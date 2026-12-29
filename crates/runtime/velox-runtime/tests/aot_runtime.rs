#![cfg(all(target_os = "linux", target_has_atomic = "64", feature = "aot"))]
use std::{
    fs,
    path::PathBuf,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use velox_shm_ipc::PosixSpmrMapping;
#[test]
#[ignore = "explicit synthetic AOT fixture generated with the compiler feature"]
fn signed_aot_runtime_process_verifies_and_observes() {
    let fixture =
        PathBuf::from(std::env::var_os("VELOX_RUNTIME_AOT_FIXTURE").expect("fixture location"));
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let name = format!("/velox-aot-runtime-{}-{nonce}", std::process::id());
    let root =
        std::env::temp_dir().join(format!("velox-aot-runtime-{}-{nonce}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("model.yaml"),
        include_str!("../../../../canonical_model/signals.yaml")
            .replace("default_ttl_ms: 100", "default_ttl_ms: 10000"),
    )
    .unwrap();
    fs::write(
        root.join("replay.jsonl"),
        "{\"signal_id\":101,\"value\":10.0,\"quality\":0}\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rt_collector"))
        .args([&name, "8"])
        .arg(root.join("model.yaml"))
        .arg(root.join("replay.jsonl"))
        .arg("71")
        .output()
        .unwrap();
    assert!(out.status.success());
    let run = |artifact: PathBuf| {
        Command::new(env!("CARGO_BIN_EXE_signal_sentinel"))
            .arg(&name)
            .arg(root.join("model.yaml"))
            .args(["1", "3000"])
            .arg(root.join("primary"))
            .arg(root.join("fallback"))
            .arg("aot")
            .arg(artifact)
            .arg(fixture.join("test-only.manifest.json"))
            .arg(fixture.join("test-only.sig"))
            .arg(fixture.join("test-only.pub"))
            .output()
            .unwrap()
    };
    let artifact = fixture.join("test-only.cwasm");
    let mut tampered = fs::read(&artifact).unwrap();
    tampered[0] ^= 1;
    fs::write(root.join("tampered.cwasm"), tampered).unwrap();
    let bad = run(root.join("tampered.cwasm"));
    assert!(!bad.status.success());
    let good = run(artifact);
    assert!(
        good.status.success(),
        "{}",
        String::from_utf8_lossy(&good.stderr)
    );
    let obs: serde_json::Value = serde_json::from_slice(&good.stdout).unwrap();
    assert_eq!(obs["score"], 10000);
    assert_eq!(obs["fallback"], false);
    PosixSpmrMapping::unlink_after_shutdown(&name).unwrap();
    fs::remove_dir_all(root).unwrap();
}
