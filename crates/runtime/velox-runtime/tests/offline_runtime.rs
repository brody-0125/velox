#![cfg(all(target_os = "linux", target_has_atomic = "64", feature = "jit"))]
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use velox_runtime::Catalog;
use velox_shm_ipc::PosixSpmrMapping;

struct Fixture {
    root: PathBuf,
    name: String,
}
impl Fixture {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("velox-runtime-{}-{nonce}", std::process::id()));
        fs::create_dir(&root).unwrap();
        Self {
            name: format!("/velox-rt-{}-{nonce}", std::process::id()),
            root,
        }
    }
    fn inputs(&self) {
        let yaml = include_str!("../../../../canonical_model/signals.yaml")
            .replace("default_ttl_ms: 100", "default_ttl_ms: 10000");
        fs::write(self.root.join("model.yaml"), yaml).unwrap();
        fs::write(
            self.root.join("replay.jsonl"),
            include_str!("../../../../examples/replay.jsonl"),
        )
        .unwrap();
    }
    fn collect(&self) {
        let out = Command::new(env!("CARGO_BIN_EXE_rt_collector"))
            .args([&self.name, "8"])
            .arg(self.root.join("model.yaml"))
            .arg(self.root.join("replay.jsonl"))
            .arg("55")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap()["published"],
            4
        );
    }
    fn consumer(&self, bin: &str, extra: &[&Path]) -> Vec<Value> {
        let mut cmd = Command::new(bin);
        cmd.arg(&self.name)
            .arg(self.root.join("model.yaml"))
            .args(["4", "3000"])
            .arg(self.root.join("primary"))
            .arg(self.root.join("fallback"));
        for e in extra {
            cmd.arg(e);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );

        let stderr = String::from_utf8(out.stderr).unwrap();
        let states: Vec<_> = stderr
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|event| event["kind"] == "service_lifecycle")
            .map(|event| event["state"].as_str().unwrap().to_owned())
            .collect();
        let records: Vec<Value> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        if records
            .iter()
            .any(|record| record["newly_quarantined"] == true)
        {
            assert_eq!(states, ["STARTING", "READY", "DEGRADED"]);
        } else {
            assert_eq!(states, ["STARTING", "READY"]);
        }
        records
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = PosixSpmrMapping::unlink_after_shutdown(&self.name);
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn actual_collector_and_independent_observers() {
    let f = Fixture::new();
    f.inputs();
    let bytes =
        wat::parse_str("(module (func(export \"evaluate\")(param i32)(result i32) local.get 0))")
            .unwrap();
    let wasm = f.root.join("score.wasm");
    fs::write(&wasm, bytes).unwrap();
    f.collect();
    let sentinel = f.consumer(
        env!("CARGO_BIN_EXE_signal_sentinel"),
        &[Path::new("wasm"), &wasm],
    );
    assert_eq!(sentinel.len(), 4);
    for (index, row) in sentinel.iter().enumerate() {
        assert_eq!(row["frame_seq"], index + 1);
        assert!(row.get("quality").is_some());
        assert!(row.get("signal_quality").is_none());
        assert_eq!(row["time_trusted"], false);
    }
    assert_eq!(sentinel[0]["score"], 10000);
    assert_eq!(sentinel[1]["score"], 250);
    assert_eq!(sentinel[2]["quality"], "INVALID");
    assert!(sentinel[2]["score"].is_null());
    assert!(sentinel[2]["value"].is_null());
    assert_eq!(sentinel[3]["quality"], "STALE");
    assert!(sentinel[3]["score"].is_null());
    let spool = f.consumer(env!("CARGO_BIN_EXE_spool_writer"), &[]);
    assert_eq!(spool.len(), 4);
    assert_eq!(spool[0]["frame_seq"], 1);
    assert!(spool[2]["value"].is_null());
    let diag = f.consumer(env!("CARGO_BIN_EXE_local_diag_cli"), &[]);
    assert_eq!(diag.len(), 4);
    assert_eq!(diag[3]["frame_seq"], 4);
    assert_eq!(diag[2]["signal_quality"], "INVALID");
    assert!(diag[2].get("score").is_none());
    let metrics = f.consumer(env!("CARGO_BIN_EXE_metrics_exporter"), &[]);
    assert_eq!(metrics[0]["histogram"]["count"], 4);
    assert_eq!(metrics[0]["remote_exported"], false);
    assert!(
        fs::read_dir(f.root.join("primary/sentinel"))
            .unwrap()
            .count()
            > 0
    );
    assert!(fs::read_dir(f.root.join("primary/spool")).unwrap().count() > 0);
}
#[test]
fn trap_quarantine_never_emits_score_and_other_consumer_continues() {
    let f = Fixture::new();
    f.inputs();
    let bytes =
        wat::parse_str("(module (func(export \"evaluate\")(param i32)(result i32) unreachable))")
            .unwrap();
    let wasm = f.root.join("fail.wasm");
    fs::write(&wasm, bytes).unwrap();
    f.collect();
    let s = f.consumer(
        env!("CARGO_BIN_EXE_signal_sentinel"),
        &[Path::new("wasm"), &wasm],
    );
    assert_eq!(s[0]["newly_quarantined"], true);
    assert_eq!(s[0]["fallback"], true);
    assert_eq!(s[1]["newly_quarantined"], false);
    assert_eq!(s[1]["fallback"], true);
    assert!(s.iter().all(|x| x["score"].is_null()));
    let files: Vec<_> = fs::read_dir(f.root.join("primary/sentinel"))
        .unwrap()
        .map(|x| x.unwrap().path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("security_audit")
        })
        .collect();
    assert_eq!(files.len(), 1);
    assert_eq!(fs::read_to_string(&files[0]).unwrap().lines().count(), 1);
    let diag = f.consumer(env!("CARGO_BIN_EXE_local_diag_cli"), &[]);
    assert_eq!(diag.len(), 4);
}
#[test]
fn bad_input_is_rejected_before_mapping_creation() {
    let f = Fixture::new();
    f.inputs();
    fs::write(
        f.root.join("replay.jsonl"),
        "{\"signal_id\":999,\"value\":1,\"quality\":0}\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rt_collector"))
        .args([&f.name, "8"])
        .arg(f.root.join("model.yaml"))
        .arg(f.root.join("replay.jsonl"))
        .arg("55")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(PosixSpmrMapping::open_producer(&f.name).is_err());
}
#[test]
fn invalid_model_and_quality_are_rejected() {
    let yaml = include_str!("../../../../canonical_model/signals.yaml");
    assert!(Catalog::from_yaml(&yaml.replace("signal_id: 102", "signal_id: 101")).is_err());
    let c = Catalog::from_yaml(yaml).unwrap();
    assert!(c.normalize(101, 10., 3).is_err());
    assert_eq!(c.normalize(101, f64::NAN, 0).unwrap(), (0., 2));
}
