# 0005 — Run HTTP journal operations on a bounded writer

English / [한국어](0005-spool-writer.ko.md)

| Field | Value |
| --- | --- |
| Status | Proposed |
| Owner and date | Velox maintainers, 2026-12-29 |
| Scope | velox-metrics-exporter and velox-spool. OBS-04, OBS-05, DEL-04 through DEL-06 and DEL-08 |
| Evidence | [Prototype on a7e6813](https://github.com/brody-0125/velox/actions/runs/52476332950), [writer tests](https://github.com/brody-0125/velox/actions/runs/52477883705) |
| Implementation | [Writer](../../crates/observability/velox-metrics-exporter/src/http_sink/writer.rs) and [retention probe](../../crates/observability/velox-metrics-exporter/examples/retention_probe.rs) |

## Context and options

On a single Tokio executor with 32 concurrent loopback sends, inline journal work delayed an independent task by 56.49 ms at p99. A prototype with one writer and four command slots reduced that delay to 0.20 ms. Its throughput increased by only 1.1%. These medians cover four runs on a hosted Linux runner. A separate blocking task per operation would still need an ownership and admission policy for the queue and its write budget.

## Decision

Offer a dedicated thread in the exporter. Keep the spool synchronous and the existing borrowed queue API available. Use four slots in the retention probe. At 32 concurrent sends, the prototype's request p99 was 95.13, 87.46 and 96.76 ms for one, four and 32 slots. Measure the target workload before choosing a capacity.

The writer owns one queue. An admitted command finishes even if its caller disappears. Only a successful stage result permits HTTP. Cancellation can leave an unknown record. A verified response must still pass atomic receipt replacement before the caller sees success. No automatic retry, early acknowledgement or change to the on-disk format is involved.

## Consequences and migration

Use the [writer API](../design/observability.md#http-spool-writer) for concurrent sends. Stop submitting, wait for producers, then await shutdown before reopening the same directories. Rolling back to inline storage requires the same drain. After a crash, inspect the existing journal before deciding how to reconcile unknown records. A bounded channel leaves callers waiting with their data, so the application must also bound in-flight requests and bytes.

## Verification

Run `cargo test --locked -p velox-metrics-exporter -p velox-spool`. Check worker exit, cancellation, a failed stage without a connection, process death before a response, partial rejection and restart. The tests cannot establish power-loss behavior on a specific storage device.
