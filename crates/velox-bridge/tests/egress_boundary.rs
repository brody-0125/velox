use serde_json::{json, Value};
use std::{fs, io, time::SystemTime};
use velox_bridge::{
    check_egress_plaintext, BridgeError, CompressedBatch, DispatchAction, EgressError,
    EventPriority::NormalTelemetry, GuardedEvent, GuardedTelemetryDispatcher, TelemetrySink,
    ZenohBridgeEgressHandler,
};
use velox_spool::{PersistentTelemetryQueue, SpoolClass};

fn envelope(trusted: bool) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "transport_mode": "listen_only",
        "privacy": {"scrubbed": true},
        "time": {"time_trusted": trusted},
        "checksum_sha256": "a".repeat(64),
        "value": 12
    }))
    .unwrap()
}

struct Counter(usize);

impl TelemetrySink for Counter {
    fn send_plain(&mut self, _: &GuardedEvent) -> io::Result<()> {
        self.0 += 1;
        Ok(())
    }
    fn send_batch(&mut self, _: &CompressedBatch) -> io::Result<()> {
        panic!("unexpected batch")
    }
}

#[test]
fn denied_event_cannot_flush_or_advance_the_pending_batch() {
    let mut d = GuardedTelemetryDispatcher::new(4096, 10).unwrap();
    let body = envelope(true);
    assert_eq!(
        d.enqueue("telemetry/first", &body, NormalTelemetry, 1)
            .unwrap(),
        DispatchAction::Buffered
    );
    let conflicting = String::from_utf8(body)
        .unwrap()
        .replace("12", r#"12,"value":13"#);
    assert!(d
        .enqueue(
            "telemetry/speed",
            conflicting.as_bytes(),
            NormalTelemetry,
            100
        )
        .is_err());
    assert!(d.poll(10).unwrap().is_none());
    let pending = d.poll(11).unwrap().unwrap();
    assert_eq!(pending.count(), 1);
    assert_eq!(pending.events()[0].key(), "telemetry/first");
}

#[test]
fn offload_requires_event_trust_and_logs_only_fixed_denial_metadata() {
    let unique = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("velox-egress-{}-{unique}", std::process::id()));
    let queue = PersistentTelemetryQueue::new(root.join("primary"), root.join("fallback"));
    let mut h = ZenohBridgeEgressHandler::new(queue, 10);
    let mut sink = Counter(0);
    let key = "telemetry/rejected-name";
    let local = envelope(false);
    assert!(GuardedEvent::new(key, &local, NormalTelemetry).is_ok());
    assert_eq!(
        check_egress_plaintext(key, &local),
        Err(EgressError::Blocked("UNTRUSTED_TIME".into()))
    );
    for (now, payload) in [
        (1, local.as_slice()),
        (2, b"rejected-body".as_slice()),
        (11, b"rejected-body".as_slice()),
    ] {
        assert!(matches!(
            h.forward_to_remote(&mut sink, key, payload, now),
            Err(BridgeError::Egress(_))
        ));
    }
    assert_eq!(sink.0, 0);
    assert_eq!(h.metrics.egress_blocked, 3);
    assert_eq!(h.metrics.audit_records_written, 2);
    assert_eq!(h.metrics.audit_throttled, 1);
    assert!(h
        .audit_queue
        .segment_paths(SpoolClass::MediumWindow)
        .unwrap()
        .is_empty());
    let files = h
        .audit_queue
        .segment_paths(SpoolClass::SecurityAudit)
        .unwrap();
    let data = fs::read_to_string(&files[0]).unwrap();
    let records: Vec<Value> = data
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        records,
        [
            json!({"event":"security_audit","code":"REMOTE_EGRESS_BLOCKED","reason":"UNTRUSTED_TIME","payload_bytes":local.len(),"ts_boot_ms":1}),
            json!({"event":"security_audit","code":"REMOTE_EGRESS_BLOCKED","reason":"INVALID_JSON","payload_bytes":13,"ts_boot_ms":11}),
        ]
    );
    h.forward_to_remote(&mut sink, "telemetry/ok", &envelope(true), 12)
        .unwrap();
    assert_eq!(sink.0, 1);
    fs::remove_dir_all(root).unwrap();
}
