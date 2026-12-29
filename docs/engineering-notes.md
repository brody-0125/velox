# Engineering notes

English / [한국어](engineering-notes.ko.md)

## When zero is a valid reading

If a speed sensor stops reporting, I want readers to distinguish silence from a stopped vehicle. The [speed registry](../canonical_model/signals.yaml) accepts zero. For an out-of-range value the [catalog](../crates/runtime/velox-runtime/src/catalog.rs) stores a placeholder with invalid quality. The reader checks quality before exposing a number. An invalid value stays invalid even after the freshness deadline.

Run the [example](../README.md#quick-start) and compare frames 3 and 4 in `sentinel.jsonl`. Both carry a null value, but the status explains whether the input failed validation or was already stale. The clock measures age since ingestion. It cannot tell us how long the sensor took to deliver the sample.

## What a slow reader can miss

For repeatable input I use a sealed snapshot. Each process walks the same frames, even if another reader takes longer than expected. That makes it useful for comparing outputs but unsuitable for measuring loss under sustained writes.

For concurrent observation I use a fixed-size [SPMR ring](architecture.md#interprocess-communication). The producer overwrites the oldest frame when the ring fills. A slow reader can resume without blocking the producer, at the cost of missing frames. Its next successful read reports the overrun delta. That reporting cursor is process-local, so a restart breaks continuity. See the [ring measurements](validation.md) for the workload and limits.

## When it is safe to reclaim storage

A successful send answers a narrower question than a durable commit. A local endpoint can accept a batch before the downstream store persists it. Reclaiming the only copy at that point leaves a gap if the receiver fails.

The [guarded transport](guarded-egress.md) separates acceptance from durable receipts. The [recovery checks](time-retention.md) compare retained batches and journal records after interruption. The storage budget still matters. Inspect [spool write budgets](local-spool-write-budgets.md) when deciding what can be retained during a long outage.
