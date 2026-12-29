use crate::{
    otlp_json::{self, SpanError},
    AdaptiveEdgeSampler, SampleDecision, SpanSampleInput,
};
use serde_json::{json, Value};
#[cfg(test)]
use sha2::{Digest, Sha256};
use velox_bridge::{
    CompressedBatch, CompressionError, DispatchAction, EgressError, EventPriority, GuardedBatch,
    GuardedEvent, GuardedTelemetryDispatcher, ZstdDictBatchCompressor, LOCAL_TIME_SUBJECT,
};
#[derive(Debug)]
pub enum PipelineError {
    Egress(EgressError),
    Compression(CompressionError),
    CompressionWithBatch {
        error: CompressionError,
        batch: GuardedBatch,
    },
    Span(SpanError),
    Serialization(serde_json::Error),
}
impl From<EgressError> for PipelineError {
    fn from(e: EgressError) -> Self {
        Self::Egress(e)
    }
}
impl From<CompressionError> for PipelineError {
    fn from(e: CompressionError) -> Self {
        Self::Compression(e)
    }
}
impl From<SpanError> for PipelineError {
    fn from(e: SpanError) -> Self {
        Self::Span(e)
    }
}
impl From<serde_json::Error> for PipelineError {
    fn from(e: serde_json::Error) -> Self {
        Self::Serialization(e)
    }
}
#[derive(Debug)]
pub enum ExportOutcome {
    Dropped,
    Buffered,
    LocalOnly(GuardedEvent),
    SendImmediateRaw(GuardedEvent),
    SendBatchCompressed {
        batch: GuardedBatch,
        compressed: CompressedBatch,
    },
}
/// Observation times remain distinct: UTC span boundaries and boot-relative ingestion.
#[derive(Debug, Clone, Copy)]
pub struct SpanObservation<'a> {
    pub span_name: &'a str,
    pub start_utc_ns: u64,
    pub end_utc_ns: u64,
    pub canon_signal: &'a str,
    pub ingest_boot_ns: u64,
}
pub struct OtlpExportPipeline {
    sampler: AdaptiveEdgeSampler,
    dispatcher: GuardedTelemetryDispatcher,
    compressor: ZstdDictBatchCompressor,
}
impl OtlpExportPipeline {
    pub fn new(
        rate: u16,
        max_bytes: usize,
        max_age_ms: u64,
        dict: &[u8],
        dict_id: u32,
        dict_sha: &str,
        zstd_level: i32,
    ) -> Result<Self, PipelineError> {
        Ok(Self {
            sampler: AdaptiveEdgeSampler::new(rate),
            dispatcher: GuardedTelemetryDispatcher::new(max_bytes, max_age_ms)?,
            compressor: ZstdDictBatchCompressor::new(
                dict, dict_id, dict_sha, zstd_level, max_bytes,
            )?,
        })
    }
    fn compress(&mut self, batch: GuardedBatch) -> Result<ExportOutcome, PipelineError> {
        match self.compressor.compress_batch(&batch) {
            Ok(compressed) => Ok(ExportOutcome::SendBatchCompressed { batch, compressed }),
            Err(error) => Err(PipelineError::CompressionWithBatch { error, batch }),
        }
    }
    pub fn process_span(
        &mut self,
        sample: &SpanSampleInput,
        observation: SpanObservation<'_>,
        now_ms: u64,
    ) -> Result<ExportOutcome, PipelineError> {
        self.process(sample, observation, now_ms, None)
    }
    /// For authenticated off-host HTTP. Missing clock evidence demotes the
    /// observation to a boot-relative record, with no UTC fields.
    pub fn process_host_span(
        &mut self,
        sample: &SpanSampleInput,
        observation: SpanObservation<'_>,
        now_ms: u64,
        clock: Option<&velox_os_adapters::host_clock::ClockEvidence>,
    ) -> Result<ExportOutcome, PipelineError> {
        let mut checked = *sample;
        checked.time_trusted &= clock.is_some_and(|c| {
            c.covers_span(
                observation.start_utc_ns,
                observation.end_utc_ns,
                observation.ingest_boot_ns,
            )
        });
        self.process(&checked, observation, now_ms, clock)
    }
    fn process(
        &mut self,
        sample: &SpanSampleInput,
        observation: SpanObservation<'_>,
        now_ms: u64,
        clock: Option<&velox_os_adapters::host_clock::ClockEvidence>,
    ) -> Result<ExportOutcome, PipelineError> {
        let SpanObservation {
            span_name,
            start_utc_ns: start_ns,
            end_utc_ns: end_ns,
            canon_signal,
            ingest_boot_ns: boot_time_ns,
        } = observation;
        let (priority, reason) = match self.sampler.decide(sample) {
            SampleDecision::Drop => return Ok(ExportOutcome::Dropped),
            SampleDecision::EmitBatch => (EventPriority::NormalTelemetry, None),
            SampleDecision::EmitImmediate(r) => (EventPriority::CriticalAudit, Some(r)),
        };
        if !sample.ctx.valid() {
            return Err(SpanError::InvalidId.into());
        }
        if !otlp_json::signal_name_valid(canon_signal) || !otlp_json::signal_name_valid(span_name) {
            return Err(SpanError::InvalidName.into());
        }
        let (event, key) = if !sample.time_trusted {
            // OTLP timestamps must be Unix epoch. Preserve only boot-relative evidence locally.
            let value = json!({"name":span_name,"signal":canon_signal,"boot_time_ns":boot_time_ns,"reason":reason.unwrap_or("UNTRUSTED_TIME")});
            (envelope(value, false)?, LOCAL_TIME_SUBJECT.to_string())
        } else {
            let span = otlp_json::build_otlp_span(
                &sample.ctx,
                span_name,
                start_ns,
                end_ns,
                reason,
                canon_signal,
                boot_time_ns,
            )?;
            (envelope(span, true)?, format!("telemetry/{canon_signal}"))
        };
        if !sample.time_trusted {
            return Ok(ExportOutcome::LocalOnly(GuardedEvent::new(
                &key, &event, priority,
            )?));
        }
        let guarded = match clock {
            Some(clock) => GuardedEvent::new_observed_span(&key, &event, priority, clock)?,
            None => GuardedEvent::new(&key, &event, priority)?,
        };
        match self.dispatcher.enqueue_guarded(guarded, now_ms)? {
            DispatchAction::Buffered => Ok(ExportOutcome::Buffered),
            DispatchAction::SendImmediate(e) => Ok(ExportOutcome::SendImmediateRaw(e)),
            DispatchAction::SendBatch(b) => self.compress(b),
        }
    }
    pub fn poll(&mut self, now: u64) -> Result<Option<ExportOutcome>, PipelineError> {
        match self.dispatcher.poll(now)? {
            Some(b) => Ok(Some(self.compress(b)?)),
            None => Ok(None),
        }
    }
    pub fn flush(&mut self) -> Result<Option<ExportOutcome>, PipelineError> {
        match self.dispatcher.flush() {
            Some(b) => Ok(Some(self.compress(b)?)),
            None => Ok(None),
        }
    }
}
fn envelope(body: Value, trusted: bool) -> Result<Vec<u8>, serde_json::Error> {
    velox_bridge::encode_envelope(
        &json!({"transport_mode":"listen_only","privacy":{"scrubbed":true},"time":{"time_trusted":trusted,"ts_utc":null},"span":body}),
    )
}
pub(crate) fn span_from_event(event: &GuardedEvent) -> Result<Value, serde_json::Error> {
    let e: Value = serde_json::from_slice(event.payload())?;
    Ok(e["span"].clone())
}
#[cfg(test)]
mod tests {
    use super::*;
    use velox_metrics_ns::OtelTraceContext;
    #[test]
    fn anomaly_bypass_batch_and_untrusted_local() {
        let dict = b"telemetry resourceSpans spanId traceId startTimeUnixNano";
        let hash = format!("{:x}", Sha256::digest(dict));
        let mut p = OtlpExportPipeline::new(10000, 16384, 500, dict, 8, &hash, 1).unwrap();
        let mut i = SpanSampleInput {
            ctx: OtelTraceContext::root(1, 1, 1).unwrap(),
            is_error: false,
            is_quarantined: false,
            is_anti_rollback_err: false,
            shm_drop_delta: 0,
            spool_tmpfs_fallback_delta: 0,
            time_trusted: true,
        };
        assert!(matches!(
            p.process_span(
                &i,
                SpanObservation {
                    span_name: "collect",
                    start_utc_ns: 100,
                    end_utc_ns: 101,
                    canon_signal: "speed",
                    ingest_boot_ns: 7
                },
                0
            )
            .unwrap(),
            ExportOutcome::Buffered
        ));
        i.is_error = true;
        assert!(matches!(
            p.process_span(
                &i,
                SpanObservation {
                    span_name: "collect",
                    start_utc_ns: 100,
                    end_utc_ns: 101,
                    canon_signal: "speed",
                    ingest_boot_ns: 8
                },
                1
            )
            .unwrap(),
            ExportOutcome::SendImmediateRaw(_)
        ));
        assert!(
            matches!(p.poll(500).unwrap(),Some(ExportOutcome::SendBatchCompressed{batch,..})if batch.count()==1)
        );
        i.time_trusted = false;
        let mut asserted = i;
        asserted.time_trusted = true;
        assert!(
            matches!(p.process_host_span(&asserted,SpanObservation{span_name:"collect",start_utc_ns:100,end_utc_ns:101,canon_signal:"speed",ingest_boot_ns:9},501,None).unwrap(),ExportOutcome::LocalOnly(ev)if !ev.time_trusted() && !ev.host_time_checked() && !String::from_utf8_lossy(ev.payload()).contains("startTimeUnixNano"))
        );
        assert!(
            matches!(p.process_span(&i,SpanObservation{span_name:"collect",start_utc_ns:100,end_utc_ns:101,canon_signal:"speed",ingest_boot_ns:9},501).unwrap(),ExportOutcome::LocalOnly(ev)if !String::from_utf8_lossy(ev.payload()).contains("startTimeUnixNano"))
        );
    }
}
