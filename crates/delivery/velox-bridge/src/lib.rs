#![forbid(unsafe_code)]
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
pub use velox_egress_guard::{encode_envelope, BATCH_SUBJECT, LOCAL_TIME_SUBJECT};
use velox_egress_guard::{inspect_envelope, EnvelopeFacts};
use velox_spool::{PersistentTelemetryQueue, SpoolClass};
pub mod local_access;
pub mod local_transport;
#[cfg(target_os = "linux")]
pub mod peer_gate;
pub mod zstd_batch;
pub use zstd_batch::{CompressedBatch, CompressionError, ZstdDictBatchCompressor};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventPriority {
    NormalTelemetry,
    CriticalAudit,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EgressError {
    Blocked(String),
    EmptyPayload,
    TooLarge,
    ClockRegression,
    InvalidBatchConfig,
    Serialization,
}
/// The final host-clock check refused a previously constructed span.
pub const UNVERIFIED_HOST_TIME: &str = "UNVERIFIED_HOST_TIME";

fn checked_facts(key: &str, payload: &[u8]) -> Result<EnvelopeFacts, EgressError> {
    if payload.is_empty() {
        return Err(EgressError::EmptyPayload);
    }
    inspect_envelope(key, payload).map_err(|reason| EgressError::Blocked(reason.into()))
}

pub fn check_egress_plaintext(key: &str, payload: &[u8]) -> Result<(), EgressError> {
    checked_facts(key, payload)?
        .require_remote()
        .map_err(|reason| EgressError::Blocked(reason.into()))
}

/// Checked plaintext for local staging. Remote sinks must also check observation time trust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardedEvent {
    key: String,
    payload: Vec<u8>,
    priority: EventPriority,
    facts: EnvelopeFacts,
    host_time_checked: bool,
}
impl GuardedEvent {
    pub fn new(key: &str, payload: &[u8], priority: EventPriority) -> Result<Self, EgressError> {
        let facts = checked_facts(key, payload)?;
        Ok(Self {
            key: key.into(),
            payload: payload.into(),
            priority,
            facts,
            host_time_checked: false,
        })
    }
    /// Bind an OTLP span to fresh evidence on the originating host. An ordinary
    /// decoded envelope cannot set this private fact, even with a valid checksum.
    pub fn new_observed_span(
        key: &str,
        payload: &[u8],
        priority: EventPriority,
        clock: &velox_os_adapters::host_clock::ClockEvidence,
    ) -> Result<Self, EgressError> {
        let mut event = Self::new(key, payload, priority)?;
        let body: Value =
            serde_json::from_slice(payload).map_err(|_| EgressError::Serialization)?;
        let span = &body["span"];
        let span_times = || {
            let start = span["startTimeUnixNano"].as_str()?.parse().ok()?;
            let end = span["endTimeUnixNano"].as_str()?.parse().ok()?;
            let mut fields = span["attributes"]
                .as_array()?
                .iter()
                .filter(|v| v["key"] == "velox.boot_time_ns");
            let ingest = fields.next()?["value"]["intValue"].as_str()?.parse().ok()?;
            fields.next().is_none().then_some((start, end, ingest))
        };
        if !event.time_trusted()
            || !span_times()
                .is_some_and(|(start, end, ingest)| clock.covers_span(start, end, ingest))
        {
            return Err(EgressError::Blocked(UNVERIFIED_HOST_TIME.into()));
        }
        event.host_time_checked = true;
        Ok(event)
    }
    pub fn host_time_checked(&self) -> bool {
        self.host_time_checked
    }
    pub fn time_trusted(&self) -> bool {
        self.facts.time_trusted
    }
    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
    pub fn priority(&self) -> EventPriority {
        self.priority
    }
    fn envelope_line(&self) -> Result<Vec<u8>, EgressError> {
        let parsed: Value =
            serde_json::from_slice(&self.payload).map_err(|_| EgressError::Serialization)?;
        let mut line = serde_json::to_vec(&json!({"key":self.key,"event":parsed}))
            .map_err(|_| EgressError::Serialization)?;
        line.push(b'\n');
        Ok(line)
    }
}
/// Immutable after flush. Value equality does not identify a particular flush.
/// Use [`CompressedBatch::matches_batch`] to associate a frame with its records.
#[derive(Debug, Clone)]
pub struct GuardedBatch {
    // Each flush has a distinct allocation. Clones and frames share only this
    // marker, so retaining a frame cannot extend the plaintext's lifetime.
    origin: Arc<AtomicBool>,
    payload: Vec<u8>,
    events: Vec<GuardedEvent>,
}
impl PartialEq for GuardedBatch {
    fn eq(&self, other: &Self) -> bool {
        self.payload == other.payload && self.events == other.events
    }
}
impl Eq for GuardedBatch {}
impl GuardedBatch {
    /// All clones and compressed representations share this one attempt.
    pub fn claim_delivery(&self) -> bool {
        !self.origin.swap(true, Ordering::AcqRel)
    }
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
    pub fn count(&self) -> usize {
        self.events.len()
    }
    pub fn events(&self) -> &[GuardedEvent] {
        &self.events
    }
    pub fn time_trusted(&self) -> bool {
        self.events.iter().all(GuardedEvent::time_trusted)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchAction {
    Buffered,
    SendBatch(GuardedBatch),
    SendImmediate(GuardedEvent),
}
pub struct TelemetryBatcher {
    max_bytes: usize,
    max_age_ms: u64,
    opened_ms: Option<u64>,
    last_ms: Option<u64>,
    payload: Vec<u8>,
    events: Vec<GuardedEvent>,
}
impl TelemetryBatcher {
    pub fn new(max_bytes: usize, max_age_ms: u64) -> Result<Self, EgressError> {
        if max_bytes == 0 || max_age_ms == 0 {
            return Err(EgressError::InvalidBatchConfig);
        }
        Ok(Self {
            max_bytes,
            max_age_ms,
            opened_ms: None,
            last_ms: None,
            payload: Vec::new(),
            events: Vec::new(),
        })
    }
    fn time(&mut self, now: u64) -> Result<(), EgressError> {
        if self.last_ms.is_some_and(|p| now < p) {
            return Err(EgressError::ClockRegression);
        }
        self.last_ms = Some(now);
        Ok(())
    }
    pub fn flush(&mut self) -> Option<GuardedBatch> {
        if self.events.is_empty() {
            return None;
        }
        self.opened_ms = None;
        Some(GuardedBatch {
            origin: Arc::new(AtomicBool::new(false)),
            payload: std::mem::take(&mut self.payload),
            events: std::mem::take(&mut self.events),
        })
    }
    pub fn poll(&mut self, now: u64) -> Result<Option<GuardedBatch>, EgressError> {
        self.time(now)?;
        Ok(
            if self
                .opened_ms
                .is_some_and(|t| now.saturating_sub(t) >= self.max_age_ms)
            {
                self.flush()
            } else {
                None
            },
        )
    }
    pub fn enqueue(
        &mut self,
        event: GuardedEvent,
        now: u64,
    ) -> Result<DispatchAction, EgressError> {
        self.time(now)?;
        if event.priority == EventPriority::CriticalAudit {
            return Ok(DispatchAction::SendImmediate(event));
        }
        let line = event.envelope_line()?;
        if line.len() > self.max_bytes {
            return Err(EgressError::TooLarge);
        }
        let must_flush = self
            .opened_ms
            .is_some_and(|t| now.saturating_sub(t) >= self.max_age_ms)
            || self
                .payload
                .len()
                .checked_add(line.len())
                .is_none_or(|n| n > self.max_bytes);
        let batch = if must_flush { self.flush() } else { None };
        self.opened_ms.get_or_insert(now);
        self.payload.extend_from_slice(&line);
        self.events.push(event);
        Ok(batch
            .map(DispatchAction::SendBatch)
            .unwrap_or(DispatchAction::Buffered))
    }
}
pub struct GuardedTelemetryDispatcher {
    batcher: TelemetryBatcher,
}
impl GuardedTelemetryDispatcher {
    pub fn new(max_bytes: usize, max_age_ms: u64) -> Result<Self, EgressError> {
        Ok(Self {
            batcher: TelemetryBatcher::new(max_bytes, max_age_ms)?,
        })
    }
    pub fn enqueue(
        &mut self,
        key: &str,
        payload: &[u8],
        priority: EventPriority,
        now: u64,
    ) -> Result<DispatchAction, EgressError> {
        self.batcher
            .enqueue(GuardedEvent::new(key, payload, priority)?, now)
    }
    pub fn enqueue_guarded(
        &mut self,
        event: GuardedEvent,
        now: u64,
    ) -> Result<DispatchAction, EgressError> {
        self.batcher.enqueue(event, now)
    }
    pub fn poll(&mut self, now: u64) -> Result<Option<GuardedBatch>, EgressError> {
        self.batcher.poll(now)
    }
    pub fn flush(&mut self) -> Option<GuardedBatch> {
        self.batcher.flush()
    }
}
/// A successful return acknowledges the sink's documented acceptance boundary,
/// not end-to-end delivery. A failed write can have an unknown outcome.
pub trait TelemetrySink {
    fn send_plain(&mut self, event: &GuardedEvent) -> io::Result<()>;
    fn send_batch(&mut self, batch: &CompressedBatch) -> io::Result<()>;
}
#[derive(Debug, Default)]
pub struct BridgeMetrics {
    pub egress_allowed: u64,
    pub egress_blocked: u64,
    pub drop_counters: HashMap<String, u64>,
    pub audit_records_written: u64,
    pub audit_throttled: u64,
    pub sink_failures: u64,
}
pub struct ZenohBridgeEgressHandler {
    pub audit_queue: PersistentTelemetryQueue,
    pub metrics: BridgeMetrics,
    last_audit: Option<u64>,
    min_audit_interval_ms: u64,
}
impl ZenohBridgeEgressHandler {
    pub fn new(queue: PersistentTelemetryQueue, min_audit_interval_ms: u64) -> Self {
        Self {
            audit_queue: queue,
            metrics: BridgeMetrics::default(),
            last_audit: None,
            min_audit_interval_ms,
        }
    }
    pub fn forward_to_remote(
        &mut self,
        sink: &mut impl TelemetrySink,
        key: &str,
        raw_payload: &[u8],
        now: u64,
    ) -> Result<(), BridgeError> {
        let checked =
            GuardedEvent::new(key, raw_payload, EventPriority::NormalTelemetry).and_then(|event| {
                event
                    .facts
                    .require_remote()
                    .map_err(|reason| EgressError::Blocked(reason.into()))?;
                Ok(event)
            });
        let event = match checked {
            Ok(e) => {
                self.metrics.egress_allowed += 1;
                e
            }
            Err(e) => {
                self.metrics.egress_blocked += 1;
                let reason = match &e {
                    EgressError::Blocked(r) => r.clone(),
                    _ => format!("{e:?}"),
                };
                *self
                    .metrics
                    .drop_counters
                    .entry(reason.clone())
                    .or_insert(0) += 1;
                if self
                    .last_audit
                    .is_none_or(|t| now.saturating_sub(t) >= self.min_audit_interval_ms)
                {
                    // Do not copy the rejected key or payload into the security audit.
                    self.audit_queue.append_security_audit(&json!({"event":"security_audit","code":"REMOTE_EGRESS_BLOCKED","reason":reason,"payload_bytes":raw_payload.len(),"ts_boot_ms":now})).map_err(BridgeError::Spool)?;
                    self.metrics.audit_records_written += 1;
                    self.last_audit = Some(now);
                } else {
                    self.metrics.audit_throttled += 1;
                }
                return Err(BridgeError::Egress(e));
            }
        };
        if let Err(err) = sink.send_plain(&event) {
            self.metrics.sink_failures += 1;
            let value = serde_json::from_slice::<Value>(event.payload())
                .map_err(|_| BridgeError::Egress(EgressError::Serialization))?;
            self.audit_queue
                .append_record(
                    SpoolClass::MediumWindow,
                    &json!({"key":event.key(),"event":value,"delivery":"unknown"}),
                    Some(true),
                )
                .map_err(BridgeError::Spool)?;
            return Err(BridgeError::Sink(err));
        }
        Ok(())
    }
}
#[derive(Debug)]
pub enum BridgeError {
    Egress(EgressError),
    Spool(io::Error),
    Sink(io::Error),
}
#[cfg(test)]
mod tests {
    use super::*;
    fn envelope() -> Vec<u8> {
        encode_envelope(&json!({"transport_mode":"listen_only","privacy":{"scrubbed":true},"time":{"time_trusted":false,"ts_utc":null},"signal":"speed","value":12})).unwrap()
    }
    #[test]
    fn critical_immediate_does_not_drop_normal_batch() {
        let mut d = GuardedTelemetryDispatcher::new(16384, 500).unwrap();
        let p = envelope();
        assert_eq!(
            d.enqueue("telemetry/speed", &p, EventPriority::NormalTelemetry, 0)
                .unwrap(),
            DispatchAction::Buffered
        );
        assert!(matches!(
            d.enqueue("audit/health", &p, EventPriority::CriticalAudit, 50)
                .unwrap(),
            DispatchAction::SendImmediate(_)
        ));
        assert!(d.poll(499).unwrap().is_none());
        assert_eq!(d.poll(500).unwrap().unwrap().count(), 1);
    }
    #[test]
    fn reject_before_batch_and_preserve_old_batch_on_overflow() {
        let p = envelope();
        let size = GuardedEvent::new("telemetry/a", &p, EventPriority::NormalTelemetry)
            .unwrap()
            .envelope_line()
            .unwrap()
            .len();
        let mut d = GuardedTelemetryDispatcher::new(size, 500).unwrap();
        assert!(d
            .enqueue("raw_can.1", &p, EventPriority::NormalTelemetry, 1)
            .is_err());
        d.enqueue("telemetry/a", &p, EventPriority::NormalTelemetry, 2)
            .unwrap();
        assert!(
            matches!(d.enqueue("telemetry/b",&p,EventPriority::NormalTelemetry,3).unwrap(),DispatchAction::SendBatch(b) if b.count()==1)
        );
        assert_eq!(d.flush().unwrap().events()[0].key(), "telemetry/b");
    }
    struct FailingSink {
        calls: usize,
    }
    impl TelemetrySink for FailingSink {
        fn send_plain(&mut self, _: &GuardedEvent) -> io::Result<()> {
            self.calls += 1;
            Err(io::ErrorKind::TimedOut.into())
        }
        fn send_batch(&mut self, _: &CompressedBatch) -> io::Result<()> {
            Err(io::ErrorKind::TimedOut.into())
        }
    }
    #[test]
    fn rejected_key_never_reaches_sink_and_timeout_spools() {
        let root = std::env::temp_dir().join(format!(
            "velox-bridge-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let queue = PersistentTelemetryQueue::new(root.join("primary"), root.join("fallback"));
        let mut h = ZenohBridgeEgressHandler::new(queue, 100);
        let mut sink = FailingSink { calls: 0 };
        let mut trusted: Value = serde_json::from_slice(&envelope()).unwrap();
        trusted["time"]["time_trusted"] = json!(true);
        let p = encode_envelope(&trusted).unwrap();
        assert!(matches!(
            h.forward_to_remote(&mut sink, "raw_can.1", &p, 10),
            Err(BridgeError::Egress(_))
        ));
        assert_eq!(sink.calls, 0);
        assert!(matches!(
            h.forward_to_remote(&mut sink, "raw_can.2", &p, 11),
            Err(BridgeError::Egress(_))
        ));
        assert_eq!(h.metrics.audit_throttled, 1);
        assert!(matches!(
            h.forward_to_remote(&mut sink, "telemetry/speed", &p, 12),
            Err(BridgeError::Sink(_))
        ));
        assert_eq!(sink.calls, 1);
        let paths = h
            .audit_queue
            .segment_paths(SpoolClass::MediumWindow)
            .unwrap();
        let v = std::fs::read_to_string(&paths[0]).unwrap();
        assert!(v.contains("unknown"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn malformed_never_constructs_guarded_event() {
        assert!(GuardedEvent::new("telemetry/a", b"bad", EventPriority::CriticalAudit).is_err())
    }
}
