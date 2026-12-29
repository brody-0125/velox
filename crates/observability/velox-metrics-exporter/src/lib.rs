#![forbid(unsafe_code)]
pub mod export_pipeline;
pub mod http_sink;
pub mod otlp_json;
pub use adaptive_sampler::{AdaptiveEdgeSampler, SampleDecision, SpanSampleInput};
pub use export_pipeline::{ExportOutcome, OtlpExportPipeline, PipelineError, SpanObservation};
pub use http_sink::{RejectionKind, ResilientOtlpHttpSink, SinkError, SinkReceipt, WireFormat};
use serde_json::json;
pub use velox_metrics_ns::sampling as adaptive_sampler;
use velox_metrics_ns::{LatencyHistogramNs, TraceConsumer};
use velox_spool::{PersistentTelemetryQueue, SpoolClass};
pub const RING_CAPACITY: usize = 4096;
#[derive(Debug, Clone, Copy)]
pub struct ExporterConfig {
    pub rt_deadline_ns: u64,
    pub max_ring_drain_per_tick: usize,
}
impl Default for ExporterConfig {
    fn default() -> Self {
        Self {
            rt_deadline_ns: 250000,
            max_ring_drain_per_tick: 512,
        }
    }
}
pub struct MetricsExporter {
    cfg: ExporterConfig,
    last_dropped: u64,
    pending: Option<(SpoolClass, serde_json::Value, bool)>,
}
impl MetricsExporter {
    pub fn new(cfg: ExporterConfig) -> Self {
        Self {
            cfg,
            last_dropped: 0,
            pending: None,
        }
    }
    /// Snapshot and drain outside the producer hot path. The caller owns the spool
    /// and must treat I/O errors as failed persistence, not a successful export.
    pub fn tick<const N: usize>(
        &mut self,
        hist: &LatencyHistogramNs,
        ring: &mut TraceConsumer<'_, N>,
        spool: &mut PersistentTelemetryQueue,
    ) -> std::io::Result<()> {
        self.flush_pending(spool)?;
        let snap = hist.take_snapshot("rt_decode");
        let dropped = ring.dropped();
        let delta = dropped.saturating_sub(self.last_dropped);
        self.last_dropped = dropped;
        let traces = ring.drain_up_to(self.cfg.max_ring_drain_per_tick);
        let critical = delta > 0
            || snap
                .percentile_upper_bound(999, 1000)
                .is_some_and(|x| x > self.cfg.rt_deadline_ns);
        let class = if critical {
            SpoolClass::SecurityAudit
        } else {
            SpoolClass::AuditLong
        };
        let event = json!({"histogram":snap,"dropped_delta":delta,"trace_samples":traces,"critical":critical});
        self.pending = Some((class, event, critical));
        self.flush_pending(spool)
    }

    fn flush_pending(&mut self, spool: &mut PersistentTelemetryQueue) -> std::io::Result<()> {
        if let Some((class, event, sync)) = &self.pending {
            spool.append_record(*class, event, Some(*sync))?;
            self.pending = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use velox_metrics_ns::SpscTraceRing;

    fn stored(queue: &PersistentTelemetryQueue, class: SpoolClass) -> Vec<serde_json::Value> {
        let mut rows = Vec::new();
        for path in queue.segment_paths(class).unwrap() {
            let data = std::fs::read_to_string(path).unwrap();
            for line in data.lines() {
                rows.push(serde_json::from_str(line).unwrap());
            }
        }
        rows
    }

    #[test]
    fn failed_spool_write_retains_interval_for_retry() {
        retry_after_two_failures(false);
    }

    #[test]
    fn a_drop_while_retrying_only_marks_the_next_interval_critical() {
        retry_after_two_failures(true);
    }

    fn retry_after_two_failures(drop_sample: bool) {
        let root = std::env::temp_dir().join(format!(
            "velox-metrics-retry-{}-{drop_sample}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let a = root.join("a");
        let b = root.join("b");
        std::fs::write(&a, b"blocked").unwrap();
        std::fs::write(&b, b"blocked").unwrap();
        let mut queue = PersistentTelemetryQueue::new(&a, &b);
        let mut ring = SpscTraceRing::<2>::new();
        let (mut producer, mut consumer) = ring.split();
        assert!(producer.push_packed(1, 5));
        let h = LatencyHistogramNs::new();
        h.record_ns(8);
        let mut exporter = MetricsExporter::new(ExporterConfig::default());
        assert!(exporter.tick(&h, &mut consumer, &mut queue).is_err());
        let first = exporter.pending.clone().unwrap();
        assert_eq!(first.0, SpoolClass::AuditLong);
        assert!(!first.2);

        // A failed retry must leave both the new samples and their histogram intact.
        assert!(producer.push_packed(2, 6));
        h.record_ns(16);
        if drop_sample {
            assert!(!producer.push_packed(3, 1_u64 << 48));
        }
        assert!(exporter.tick(&h, &mut consumer, &mut queue).is_err());
        assert_eq!(exporter.pending.as_ref(), Some(&first));

        std::fs::remove_file(&a).unwrap();
        std::fs::remove_file(&b).unwrap();
        exporter.tick(&h, &mut consumer, &mut queue).unwrap();
        assert!(exporter.pending.is_none());
        let normal = stored(&queue, SpoolClass::AuditLong);
        let critical = stored(&queue, SpoolClass::SecurityAudit);
        assert_eq!(normal.len() + critical.len(), 2);
        assert_eq!(normal[0], first.1);
        let second = if drop_sample {
            assert_eq!(critical.len(), 1);
            &critical[0]
        } else {
            assert!(critical.is_empty());
            &normal[1]
        };
        for (row, trace, duration, dropped) in [
            (&normal[0], [1, 5], 8, false),
            (second, [2, 6], 16, drop_sample),
        ] {
            assert_eq!(row["trace_samples"], json!([trace]));
            assert_eq!(row["histogram"]["count"], 1);
            assert_eq!(row["histogram"]["sum_ns"], duration);
            assert_eq!(row["dropped_delta"], u64::from(dropped));
            assert_eq!(row["critical"], dropped);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
