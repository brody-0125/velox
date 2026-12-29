use super::*;
use velox_canonical_validate::quality::Quality;
use velox_metrics_ns::sampling::{AdaptiveEdgeSampler, SampleDecision, SpanSampleInput};
use velox_metrics_ns::LatencyHistogramNs;
use velox_shm_ipc::TracedCanonicalFrame;

pub(super) struct Metrics {
    histogram: LatencyHistogramNs,
    sampler: AdaptiveEdgeSampler,
    sampled: u64,
    immediate: u64,
}

impl Metrics {
    pub(super) fn new() -> Self {
        Self {
            histogram: LatencyHistogramNs::new(),
            sampler: AdaptiveEdgeSampler::new(500),
            sampled: 0,
            immediate: 0,
        }
    }

    pub(super) fn record(
        &mut self,
        queue: &mut PersistentTelemetryQueue,
        frame: &TracedCanonicalFrame,
        now: u64,
        lost: u64,
        mut record: Value,
        quality: Quality,
    ) -> io::Result<()> {
        self.histogram.record_ns(
            now.checked_sub(frame.ingest_boot_ns)
                .ok_or_else(|| io_error("clock regression"))?,
        );
        // This slot observes only frame quality and loss. It does not
        // claim to see the separately isolated sentinel's health.
        let sample = SpanSampleInput {
            ctx: frame.otel,
            is_error: quality != Quality::Ok,
            is_quarantined: false,
            is_anti_rollback_err: false,
            shm_drop_delta: lost,
            spool_tmpfs_fallback_delta: 0,
            time_trusted: frame.time_trusted == 1,
        };
        match self.sampler.decide(&sample) {
            SampleDecision::Drop => {}
            SampleDecision::EmitBatch => {
                self.sampled += 1;
                queue.append_record(SpoolClass::AuditLong, &record, None)?;
            }
            SampleDecision::EmitImmediate(reason) => {
                self.immediate += 1;
                record["sample_reason"] = json!(reason);
                let class = if reason == "UNTRUSTED_TIME" {
                    SpoolClass::AuditLong
                } else {
                    SpoolClass::SecurityAudit
                };
                queue.append_record(class, &record, Some(true))?;
            }
        }
        Ok(())
    }

    pub(super) fn summary(&self, processed: usize, lost: u64) -> Value {
        json!({
            "kind": "local_ingest_age_summary",
            "histogram": self.histogram.take_snapshot("ingest_age_ns"),
            "processed": processed,
            "reported_overruns": lost,
            "sampled_normal": self.sampled,
            "sampled_immediate": self.immediate,
            "remote_exported": false,
        })
    }
}
