# Platform

English / [한국어](platform.ko.md)

[Design baseline](README.md) / [Source map](../package-layout.md#platform)

The platform directory groups three independent concerns. The only dependency within the directory runs from the OS adapter to the arbiter. The adapter uses the arbiter's input types. The offline audit package has no normal workspace dependencies.

## Clock evidence

The [OS adapter](../../crates/platform/velox-os-adapters/src/lib.rs) reads host state. The [clock tracker](../../crates/platform/velox-os-adapters/src/clock.rs) associates boot-relative readings with a domain and generation. A capture timestamp or explicit gateway delay bound can establish capture age within an epoch. Callers check the upper age bound against their freshness limit. The [host measurement path](../../crates/platform/velox-os-adapters/src/host_clock.rs) separately checks clock selection, authenticated contributors, uncertainty and continuity.

For example, a sample ingested 40 ns ago may have a capture age of 53–67 ns under the [worked clock example](../clock-evidence.md). At a 60 ns maximum, the capture-age bound cannot prove freshness. The basic replay TTL in [signals](signals.md) answers a different question.

## Link policy

The [bearer arbiter](../../crates/platform/velox-bearer-arbiter/src/lib.rs) carries dwell timers, the last switch time, observation history and a billing-cycle latch between calls. The caller supplies observations. Selecting a state does not configure a route or establish delivery.

| Observation | Policy consequence |
| --- | --- |
| Boot time regresses | Reset dwell and select offline. |
| Time is untrusted or voltage reaches cutoff | Reset dwell timers and return the offline state. |
| Strong Wi-Fi without verification | Signal strength alone cannot establish Wi-Fi eligibility. |
| Verified Wi-Fi weakens | Separate thresholds and hold times reduce switching. Loss of verification removes Wi-Fi immediately. |
| Cellular usage falls after hitting the hard cap | A lower reading alone cannot reset the latch. A trusted change of billing cycle allows reevaluation. |

## Offline policy and audit

The [audit ledger](../../crates/platform/velox-ota-audit/src/lib.rs) checks artifact metadata and records accepted audit state. The [read-only policy store](../../crates/platform/velox-ota-audit/src/local_policy.rs) persists revisions across restarts. The [compatibility report](../../crates/platform/velox-ota-audit/src/compatibility_report.rs) checks the target and rollback graphs independently. A compatible pair does not authorize installation. The image inventory and review records have their own [verification path](../image-evidence.md).

## Invariants

| ID | Behavior to preserve | Regression test |
| --- | --- | --- |
| PLT-01 | Unknown capture evidence cannot silently become ingestion age. | [`capture_age_is_not_ingest_age_and_unknown_stays_unknown`](../../crates/platform/velox-os-adapters/src/clock.rs) |
| PLT-02 | Age calculations reject mismatched clock domains, future events and overflow. | [`age_rejects_other_domains_future_events_and_overflow`](../../crates/platform/velox-os-adapters/src/clock.rs) |
| PLT-03 | Wi-Fi requires verification even at strong signal levels. | [`unverified_wifi_cannot_forward`](../../crates/platform/velox-bearer-arbiter/src/lib.rs) |
| PLT-04 | A trusted billing cycle change clears the hard cap and restarts the cellular hold timer. With the default policy and an eligible link, the state is `Offline` at 9,999 ms and `CellularActive` at 10,000 ms. | [`hard_cap_latched_until_trusted_cycle`](../../crates/platform/velox-bearer-arbiter/src/lib.rs), [`cellular_dwell_includes_the_exact_threshold`](../../crates/platform/velox-bearer-arbiter/src/lib.rs) |
| PLT-05 | Reopening the local policy store cannot permit a replayed or older revision. | [`revision_survives_reopen_and_cannot_be_replayed_or_rolled_back`](../../crates/platform/velox-ota-audit/src/local_policy/tests.rs) |
| PLT-06 | An incompatible rollback must fail even if the target is compatible, and vice versa. | [`rejects_incompatible_target_and_rollback_independently`](../../crates/platform/velox-ota-audit/src/compatibility_report/tests.rs) |
