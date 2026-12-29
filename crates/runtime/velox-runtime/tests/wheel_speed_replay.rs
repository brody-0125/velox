#![cfg(all(target_os = "linux", target_has_atomic = "64"))]

use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    time::{SystemTime, UNIX_EPOCH},
};
use velox_runtime::Catalog;
use velox_shm_ipc::{PosixSpmrMapping, TracedCanonicalFrame};

const MODEL: &str = include_str!("../../../../canonical_model/signals.yaml");
const REPLAY: &str = include_str!("../../../../examples/replay-wheel-speeds.jsonl");

struct Rig {
    dir: PathBuf,
    ring: String,
}

impl Rig {
    fn new() -> Self {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("velox-wheel-{}-{suffix}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self {
            ring: format!("/{}", dir.file_name().unwrap().to_str().unwrap()),
            dir,
        }
    }

    fn collect(&self, replay: &str) -> Output {
        // Simulate freshness in the direct test below. Do not make process
        // startup load a determinant of the CLI test result.
        fs::write(
            self.dir.join("model.yaml"),
            MODEL.replace("default_ttl_ms: 100\n", "default_ttl_ms: 30000\n"),
        )
        .unwrap();
        fs::write(self.dir.join("wheel.jsonl"), replay).unwrap();
        Command::new(env!("CARGO_BIN_EXE_rt_collector"))
            .args([self.ring.as_str(), "16"])
            .arg(self.dir.join("model.yaml"))
            .arg(self.dir.join("wheel.jsonl"))
            .arg("5")
            .output()
            .unwrap()
    }

    fn diagnostics(&self) -> Vec<Value> {
        let out = Command::new(env!("CARGO_BIN_EXE_local_diag_cli"))
            .arg(&self.ring)
            .arg(self.dir.join("model.yaml"))
            .args(["8", "3000"])
            .arg(self.dir.join("primary"))
            .arg(self.dir.join("fallback"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = PosixSpmrMapping::unlink_after_shutdown(&self.ring);
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn new_wheel_corners_remain_distinct_in_real_offline_replay() {
    let rig = Rig::new();
    let out = rig.collect(REPLAY);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let receipt: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(receipt["mode"], "offline_replay");
    assert_eq!(receipt["published"], 8);
    let observed = rig.diagnostics();
    assert_eq!(observed.len(), 8);
    let expected = [
        (106, "wheel_speed_fr_mps", "OK", Some(8.0)),
        (107, "wheel_speed_rl_mps", "OK", Some(9.0)),
        (108, "wheel_speed_rr_mps", "OK", Some(10.0)),
        (106, "wheel_speed_fr_mps", "OK", Some(0.0)),
        (108, "wheel_speed_rr_mps", "OK", Some(100.0)),
        (106, "wheel_speed_fr_mps", "STALE", None),
        (107, "wheel_speed_rl_mps", "INVALID", None),
        (108, "wheel_speed_rr_mps", "INVALID", None),
    ];
    for (record, (id, name, quality, value)) in observed.iter().zip(expected) {
        assert_eq!(record["signal_id"], id);
        assert_eq!(record["canon_signal"], name);
        assert_eq!(record["signal_quality"], quality);
        assert!(record.get("value").is_some());
        assert_eq!(record["value"].as_f64(), value);
        assert_eq!(record["transport_mode"], "listen_only");
        assert_eq!(record["time_trusted"], false);
    }
}

#[test]
fn replay_rejects_null_and_missing_without_publishing_the_valid_prefix() {
    for row in [
        r#"{"signal_id":106,"value":null,"quality":0}"#,
        r#"{"signal_id":106,"quality":0}"#,
        r#"{"signal_id":106,"value":false,"quality":0}"#,
    ] {
        let rig = Rig::new();
        let valid = REPLAY.lines().next().unwrap();
        let out = rig.collect(&format!("{valid}\n{row}\n"));
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(PosixSpmrMapping::open_producer(&rig.ring).is_err());
    }
}

#[test]
fn replay_age_and_range_limits_are_inclusive() {
    let c = Catalog::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../canonical_model/signals.yaml"),
    )
    .unwrap();
    let ingest_ns = 10;
    let ttl = 100_000_000;
    for id in 106..=108 {
        assert_eq!(c.normalize(id, -0.001, 0).unwrap(), (0.0, 2));
        assert_eq!(c.normalize(id, 100.001, 0).unwrap(), (0.0, 2));
        for (value, code, age, expected) in [
            (0.0, 0, ttl, "OK"),
            (100.0, 0, ttl, "OK"),
            (0.0, 0, ttl + 1, "STALE"),
            (8.0, 1, 0, "STALE"),
            (101.0, 0, ttl + 1, "INVALID"),
            (8.0, 2, ttl + 1, "INVALID"),
        ] {
            let frame =
                TracedCanonicalFrame::new_root(1, 1, ingest_ns, id, value, code, false).unwrap();
            let row = c.local_record(&frame, ingest_ns + age, 0).unwrap();
            assert_eq!(row["signal_quality"], expected);
            assert!(row.get("quality").is_none());
            assert_eq!(row["ingest_age_ns"], age);
            let visible = (expected == "OK").then_some(value);
            assert_eq!(row.get("value"), Some(&serde_json::json!(visible)));
        }
    }
}

#[test]
fn diagnostics_reject_a_regressing_boot_clock() {
    let catalog = Catalog::from_yaml(MODEL).unwrap();
    let frame = TracedCanonicalFrame::new_root(1, 1, 10, 105, 0.0, 0, false).unwrap();
    let error = catalog.local_record(&frame, 9, 0).unwrap_err();
    assert_eq!(error.to_string(), r#""boot time regression""#);
}

#[test]
fn both_publishers_reject_bad_inputs_before_creating_outputs() {
    let valid = REPLAY.lines().next().unwrap();
    let cases = [
        ("", "5"),
        (valid, "0"),
        ("{", "5"),
        (r#"{"signal_id":999,"value":0,"quality":0}"#, "5"),
        (r#"{"signal_id":105,"value":0,"quality":3}"#, "5"),
        (r#"{"signal_id":105,"value":null,"quality":0}"#, "5"),
        (r#"{"signal_id":105,"value":0,"quality":0,"source":7}"#, "5"),
    ];
    for (row, nonce) in cases {
        let rig = Rig::new();
        let replay = rig.dir.join("input.jsonl");
        let model = rig.dir.join("model.yaml");
        let output = rig.dir.join("sealed");
        fs::create_dir(&output).unwrap();
        fs::write(&model, MODEL).unwrap();
        let input = if row.is_empty() {
            String::new()
        } else {
            format!("{valid}\n{row}\n")
        };
        fs::write(&replay, input).unwrap();
        let named = Command::new(env!("CARGO_BIN_EXE_rt_collector"))
            .args([rig.ring.as_str(), "16"])
            .arg(&model)
            .arg(&replay)
            .arg(nonce)
            .output()
            .unwrap();
        assert!(!named.status.success(), "{row}");
        assert!(named.stdout.is_empty());
        assert!(PosixSpmrMapping::open_producer(&rig.ring).is_err());

        let sealed = Command::new(env!("CARGO_BIN_EXE_velox_runtime"))
            .arg("sealed")
            .arg(&model)
            .arg("unused-overlay")
            .arg(&replay)
            .arg(nonce)
            .arg(&output)
            .args(["wasm", "unused-rule"])
            .output()
            .unwrap();
        assert!(!sealed.status.success(), "{row}");
        assert_eq!(fs::read_dir(output).unwrap().count(), 0, "{row}");
    }
}

#[test]
fn replay_byte_limit_includes_the_last_byte() {
    use velox_runtime::{read_limited, MAX_REPLAY};

    let rig = Rig::new();
    let path = rig.dir.join("limit.jsonl");
    let file = fs::File::create(&path).unwrap();
    file.set_len(MAX_REPLAY as u64).unwrap();
    assert_eq!(read_limited(&path, MAX_REPLAY).unwrap().len(), MAX_REPLAY);
    file.set_len(MAX_REPLAY as u64 + 1).unwrap();
    let error = read_limited(&path, MAX_REPLAY).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn explicit_staleness_and_invalidity_survive_ingestion() {
    let c = Catalog::from_yaml(MODEL).unwrap();
    for (value, code, expected) in [
        (8.0, 1, "STALE"),
        (0.0, 2, "INVALID"),
        (101.0, 1, "INVALID"),
    ] {
        let (value, code) = c.normalize(105, value, code).unwrap();
        let frame = TracedCanonicalFrame::new_root(1, 1, 0, 105, value, code, false).unwrap();
        for now in [0, 100_000_001] {
            let output = c.local_record(&frame, now, 0).unwrap();
            assert_eq!(output["signal_quality"], expected);
            assert!(output["value"].is_null());
        }
    }
}
