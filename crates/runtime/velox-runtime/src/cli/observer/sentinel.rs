use super::*;
use crate::observe;
use velox_shm_ipc::TracedCanonicalFrame;

pub(super) fn record(
    catalog: &Catalog,
    host: &mut PooledWasmHost,
    queue: &mut PersistentTelemetryQueue,
    frame: &TracedCanonicalFrame,
    now: u64,
    lost: u64,
) -> io::Result<Value> {
    let observation = observe(catalog, host, frame, now, lost)?;
    let record = serde_json::to_value(&observation)?;
    if observation.newly_quarantined {
        let policy_score = DependencyHealth {
            required: false,
            available: false,
        };
        report_service_state(
            "sentinel",
            service_state(true, false, &[RING, policy_score]),
        );
        let event = json!({
            "event": "wasm_quarantine_observed",
            "frame_seq": frame.frame_seq,
            "rule_revision": observation.rule_revision,
            "fallback_observed": true,
            "ingest_boot_ns": frame.ingest_boot_ns,
        });
        queue.append_security_audit(&event)?;
    }
    queue.append_record(SpoolClass::AuditLong, &record, Some(true))?;
    Ok(record)
}
