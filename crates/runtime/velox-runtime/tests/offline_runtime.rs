#![cfg(all(target_os = "linux", target_has_atomic = "64", feature = "jit"))]
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use velox_runtime::{observe, Catalog};
use velox_shm_ipc::{PosixSpmrMapping, TracedCanonicalFrame};
use velox_spool::{PersistentTelemetryQueue, SpoolClass};
use velox_wasm_host::PooledWasmHost;

const MODEL: &str = include_str!("../../../../canonical_model/signals.yaml");

fn identity_rule() -> Vec<u8> {
    wat::parse_str(r#"(module (func (export "evaluate") (param i32) (result i32) local.get 0))"#)
        .unwrap()
}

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
        let yaml = MODEL.replace("default_ttl_ms: 100", "default_ttl_ms: 10000");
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

    fn metric_samples(&self) -> BTreeMap<u64, (SpoolClass, Value)> {
        let queue = PersistentTelemetryQueue::new(
            self.root.join("primary/metrics"),
            self.root.join("fallback/metrics"),
        );
        let mut samples = BTreeMap::new();
        for class in SpoolClass::ALL {
            for path in queue.segment_paths(class).unwrap() {
                for line in fs::read_to_string(path).unwrap().lines() {
                    let row: Value = serde_json::from_str(line).unwrap();
                    if row["kind"] == "local_ingest_age_summary" {
                        continue;
                    }
                    let seq = row["frame_seq"].as_u64().unwrap();
                    assert!(
                        samples.insert(seq, (class, row)).is_none(),
                        "duplicate frame {seq}"
                    );
                }
            }
        }
        samples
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
    let wasm = f.root.join("score.wasm");
    fs::write(&wasm, identity_rule()).unwrap();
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
    assert_eq!(sentinel[3]["quality"], "STALE");
    for row in &sentinel[2..] {
        assert_eq!(row.get("score"), Some(&Value::Null));
        assert_eq!(row.get("value"), Some(&Value::Null));
    }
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
    assert_eq!(metrics[0]["sampled_immediate"], 4);
    assert_eq!(metrics[0]["remote_exported"], false);
    let samples = f.metric_samples();
    assert_eq!(samples.len(), 4);
    for (seq, quality, reason, class) in [
        (1, "OK", "UNTRUSTED_TIME", SpoolClass::AuditLong),
        (2, "OK", "UNTRUSTED_TIME", SpoolClass::AuditLong),
        (3, "INVALID", "SPAN_ERROR", SpoolClass::SecurityAudit),
        (4, "STALE", "SPAN_ERROR", SpoolClass::SecurityAudit),
    ] {
        let (stored_class, row) = &samples[&seq];
        assert_eq!(*stored_class, class);
        assert_eq!(row["sample_reason"], reason);
        assert_eq!(row["reported_overruns"], 0);
        assert_eq!(row["signal_quality"], quality);
        let i = (seq - 1) as usize;
        assert_eq!(diag[i]["frame_seq"], seq);
        assert_eq!(diag[i]["signal_quality"], quality);
        assert_eq!(sentinel[i]["quality"], quality);
    }
    assert!(
        fs::read_dir(f.root.join("primary/sentinel"))
            .unwrap()
            .count()
            > 0
    );
    assert!(fs::read_dir(f.root.join("primary/spool")).unwrap().count() > 0);
}

#[test]
fn metrics_report_loss_before_quality_errors() {
    let f = Fixture::new();
    f.inputs();
    // Overwrite the first frame before the metrics reader starts.
    let mut producer = PosixSpmrMapping::create(&f.name, 4).unwrap();
    for seq in 1..=5 {
        let invalid = TracedCanonicalFrame::new_root(1, seq, 0, 101, 0.0, 2, false).unwrap();
        producer.push_frame(invalid).unwrap();
    }
    let summary = f.consumer(env!("CARGO_BIN_EXE_metrics_exporter"), &[]);
    assert_eq!(summary[0]["reported_overruns"], 1);
    let samples = f.metric_samples();
    assert_eq!(samples.len(), 4);
    let (class, row) = &samples[&2];
    assert_eq!(*class, SpoolClass::SecurityAudit);
    assert_eq!(row["signal_quality"], "INVALID");
    assert_eq!(row["reported_overruns"], 1);
    assert_eq!(row["sample_reason"], "SHM_FRAME_LOSS");
    assert_eq!(samples[&3].1["sample_reason"], "SPAN_ERROR");
}

#[test]
fn sentinel_scores_only_fresh_in_range_values() {
    let catalog = Catalog::from_yaml(MODEL).unwrap();
    let mut host =
        PooledWasmHost::from_wasm_bytes(&identity_rule(), Default::default(), -1).unwrap();
    let ttl = 100_000_000;
    for (value, code, age, quality, score) in [
        (0.0, 0, ttl, "OK", Some(0)),
        (100.0, 0, ttl, "OK", Some(100_000)),
        (0.0, 0, ttl + 1, "STALE", None),
        (8.0, 1, 0, "STALE", None),
        (101.0, 0, ttl + 1, "INVALID", None),
        (8.0, 2, ttl + 1, "INVALID", None),
    ] {
        let frame = TracedCanonicalFrame::new_root(1, 1, 10, 101, value, code, false).unwrap();
        let obs = observe(&catalog, &mut host, &frame, 10 + age, 0).unwrap();
        assert_eq!(obs.quality, quality);
        assert_eq!(obs.value, score.map(|_| value));
        assert_eq!(obs.score, score);
    }
    assert_eq!(host.telemetry.evaluations, 2);
}

#[test]
fn unrepresentable_milli_value_is_invalid_without_running_the_rule() {
    let mut registry = velox_canonical_validate::validate_yaml(MODEL).unwrap();
    let speed = registry["signals"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|signal| signal["signal_id"] == 101)
        .unwrap();
    speed["valid_range"] = serde_json::json!([0, 3_000_000]);
    let catalog = Catalog::from_yaml(&registry.to_string()).unwrap();
    let frame = TracedCanonicalFrame::new_root(1, 1, 10, 101, 3_000_000.0, 0, false).unwrap();
    assert_eq!(
        catalog.local_record(&frame, 10, 0).unwrap()["signal_quality"],
        "OK"
    );
    let mut host =
        PooledWasmHost::from_wasm_bytes(&identity_rule(), Default::default(), -1).unwrap();
    let obs = observe(&catalog, &mut host, &frame, 10, 0).unwrap();
    assert_eq!(obs.quality, "INVALID");
    assert_eq!(obs.value, None);
    assert_eq!(obs.score, None);
    assert!(!obs.fallback && !obs.newly_quarantined);
    assert_eq!(host.telemetry.evaluations, 0);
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
    assert!(s.iter().all(|x| x.get("score") == Some(&Value::Null)));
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
    assert!(Catalog::from_yaml(&MODEL.replace("signal_id: 102", "signal_id: 101")).is_err());
    let c = Catalog::from_yaml(MODEL).unwrap();
    assert!(c.normalize(101, 10., 3).is_err());
    assert_eq!(c.normalize(101, f64::NAN, 0).unwrap(), (0., 2));
}
