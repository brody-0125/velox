# Observability

English / [한국어](observability.ko.md)

[Design baseline](README.md) / [Source map](../package-layout.md#observability)

## Three paths through the code

| Caller | Data and state | Result |
| --- | --- | --- |
| [Replay metrics process](../../crates/runtime/velox-runtime/src/cli.rs) | Reads frames, records ingestion age and counts sampler decisions. | Writes a local summary with `remote_exported=false`. |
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

## HTTP spool writer

The [retention probe](../../crates/observability/velox-metrics-exporter/examples/retention_probe.rs) starts `http_sink::SpoolWriter::start(queue, 4)` and calls `writer.send(&sink, outcome)` or its time-checked variants. Existing `sink.send` callers still write inline. Neither local replay nor interval aggregation starts this thread.

Share the writer with `Arc`. Bound concurrent requests and their bytes separately. A slot holds one command. A successful HTTP attempt normally needs two commands. A full channel suspends the caller. Stop producers, await outstanding calls, recover sole ownership and call `shutdown().await` to drain and join. Reconcile uncertain operations from the journal after any worker failure. See [ADR 0005](../decisions/0005-spool-writer.md).

Read `metrics()` for reserved depth, observed high water, full reservations, submissions, completions, I/O errors, abandoned replies and worker closure errors. `admission_ns`, `queue_ns` and `service_ns` accumulate time to acquire a slot, time after admission until execution and time in storage respectively. `max_queue_ns` is the largest individual queue wait. These process-local counters can change during a snapshot. The probe emits them to stderr and preserves its stdout result.
