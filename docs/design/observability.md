# Observability

English / [한국어](observability.ko.md)

[Design baseline](README.md) / [Source map](../package-layout.md#observability)

## Three paths through the code

| Caller | Data and state | Result |
| --- | --- | --- |
| [Replay metrics process](../../crates/runtime/velox-runtime/src/cli/observer/metrics.rs) | Reads frames, records ingestion age and counts sampler decisions. | Writes a local summary with `remote_exported=false`. |
| [MetricsExporter::tick](../../crates/observability/velox-metrics-exporter/src/lib.rs) | Takes a histogram snapshot, computes a drop delta and drains a bounded number of traces. | Appends an interval to the spool and keeps one pending interval in memory on failure. |
| [OtlpExportPipeline](../../crates/observability/velox-metrics-exporter/src/export_pipeline.rs) | Combines a sampler, guarded dispatcher and dictionary compressor. | Produces an export outcome. A caller must still handle transport and receipts. |

The replay binary and exporter library have similar names. The replay process counts sampling decisions locally. It never calls the interval exporter or the HTTP sink.

## Producer and consumer

The [SPSC trace ring](../../crates/observability/velox-metrics-ns/src/trace_ring.rs) packs a 16-bit stage and a 48-bit timing delta into one slot. A full ring and an oversized delta both increment the drop counter. That counter alone cannot distinguish slow consumption from out-of-range measurements. This is separate from a shared telemetry reader's overrun counter.

The exporter retries its pending interval before draining another one. Default settings permit up to 512 trace entries per tick. The exporter marks the interval critical if it detects new drops or if the p99.9 upper bound exceeds the configured deadline. A persistent spool failure can therefore delay draining and produce more drops. The in-memory retry slot does not survive process exit.

## Sampling and time

The [sampler](../../crates/observability/velox-metrics-exporter/src/adaptive_sampler.rs) checks quarantine, anti-rollback failure, frame loss, storage fallback, span error and untrusted time in that order. The first matching condition requests immediate handling. Otherwise the trace ID determines the decision at a given rate in basis points.

Immediate handling conveys urgency only. An untrusted observation stays local under the [egress rules](delivery.md). OTLP JSON uses UTC span boundaries. Boot-relative ingestion time cannot supply missing UTC evidence. The HTTP sink checks the response separately from the sampling decision.

## Invariants

| ID | Behavior to preserve | Regression test |
| --- | --- | --- |
| OBS-01 | Reject a full ring or an oversized delta without truncation or overwriting accepted events. | [`full_and_wrap`](../../crates/observability/velox-metrics-ns/src/trace_ring.rs) |
| OBS-02 | Keep normal sampling deterministic for a fixed trace and rate. Exceptional inputs can bypass normal sampling. | [`deterministic_sampling_and_anomalies`](../../crates/observability/velox-metrics-exporter/src/adaptive_sampler.rs) |
| OBS-03 | Preserve the pending interval after a failed spool append for retry by the same instance. | [`failed_spool_write_retains_interval_for_retry`](../../crates/observability/velox-metrics-exporter/src/lib.rs) |
| OBS-04 | An anomalous observation with untrusted time must stay local. | [`anomaly_bypass_batch_and_untrusted_local`](../../crates/observability/velox-metrics-exporter/src/export_pipeline.rs) |
| OBS-05 | A partial rejection cannot confirm the entire export. | [`actual_http_json_and_partial_rejection`](../../crates/observability/velox-metrics-exporter/src/http_sink.rs) |

## Refactor review

Moving sampling out of the exporter would change the [runtime dependency closure](README.md#direct-package-dependencies). Compare fixed trace IDs, overlapping anomaly flags, the replay summary and network isolation before evaluating build size. This remains a candidate change.
