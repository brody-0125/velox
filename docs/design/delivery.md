# Delivery

English / [한국어](delivery.ko.md)

[Design baseline](README.md) / [Source map](../package-layout.md#delivery)

## Admission and dispatch

The [guard](../../crates/delivery/velox-egress-guard/src/lib.rs) checks a concrete subject and bounded envelope against [signal contracts](signals.md). The [bridge](../../crates/delivery/velox-bridge/src/lib.rs) admits guarded events, holds normal traffic for batching and handles critical events separately. The bridge checks admission before changing an existing batch. Compression preserves the relationship between the original batch and its encoded bytes.

A process-local [role assertion](../local-service-access.md) and a [Linux sender check](../software-boundaries.md) supply different evidence. Local enqueue, a native publish and an HTTP response also describe different outcomes. The optional [Zenoh sink](../../crates/delivery/velox-zenoh-sys/src/lib.rs) requires native support for a successful send and is scoped to loopback. Its batch encoding cannot be used as a standard OTLP HTTP body.

## HTTP outbox

The [HTTP sink](../../crates/observability/velox-metrics-exporter/src/http_sink.rs) evaluates replies. The [spool ledger](../../crates/delivery/velox-spool/src/delivery.rs) owns the persistent state. The following diagram applies to staged HTTP attempts only.

```mermaid
flowchart TD
    A[Complete batch] --> B{Staging succeeds?}
    B -->|No| C[No send]
    B -->|Yes| D[delivery-unknown]
    D -->|Clock expires before send| E[clock-expired]
    D -->|Response missing or ambiguous| F[Keep unknown record]
    D -->|Valid receipt and atomic replacement| G[http-accepted]
```

Staging binds the delivery identity, endpoint, wire bytes and count before sending. Losing the reply leaves uncertainty even if the receiver committed. Reopening the queue does not grant a second automatic send. After the sink validates the receipt, the spool atomically replaces the staged plaintext with a record bound to that response. Ordinary HTTP acceptance cannot demonstrate downstream durability. The [commit profile](../guarded-egress.md) adds a stricter receipt check. Use [recovery checks](../time-retention.md) to examine storage separately.

## Storage pressure

The [bounded queue](../../crates/delivery/velox-spool/src/write_budget.rs) accounts for class allowances in each directory and shares one attempt window across primary and fallback storage. Temporary replacement bytes count. A failed attempt can consume allowance without changing the visible segment. Budget counters cover one queue instance. Measure filesystem consumption separately. The [write budget guide](../local-spool-write-budgets.md) covers exhaustion and recovery.

### Admission under the directory lock

[HTTP staging](../../crates/delivery/velox-spool/src/delivery.rs) still checks delivery identity across every class. A [single pass](../../crates/delivery/velox-spool/src/write_budget.rs) counts same-class journal files and bytes. When a write budget is enabled, it counts the same journal bytes, visible segments and temporary files toward the resident limit in that pass. Replacement still charges the new bytes before publishing them. Acknowledgement and recovery take fresh measurements for their own writes.

The count belongs to one locked operation. No cache survives a lock release, another writer or a restart. Work remains linear in the directory size. The [admission tests](../../crates/delivery/velox-spool/tests/delivery.rs) exercise stale temporary files, quota boundaries, invalid links and changes between admissions.

## Invariants

| ID | Behavior to preserve | Regression test |
| --- | --- | --- |
| DEL-01 | Offload requires trust in the original observation even if the clock is trusted later. | [`remote_approval_requires_the_observations_own_time_trust`](../../crates/delivery/velox-egress-guard/tests/remote_policy.rs) |
| DEL-02 | Rejecting input cannot flush or advance a pending batch. | [`denied_event_cannot_flush_or_advance_the_pending_batch`](../../crates/delivery/velox-bridge/tests/egress_boundary.rs) |
| DEL-03 | Dispatching a critical event cannot discard the normal batch. | [`critical_immediate_does_not_drop_normal_batch`](../../crates/delivery/velox-bridge/src/lib.rs) |
| DEL-04 | An ambiguous receipt preserves the unknown batch and blocks another automatic attempt. | [`lost_receipt_cannot_clear_the_unknown_batch_or_allow_a_second_send`](../../crates/delivery/velox-spool/tests/delivery.rs) |
| DEL-05 | Expiry before send retains the payload and blocks automatic replay after restart. | [`expired_before_send_preserves_payload_and_blocks_replay_across_restart`](../../crates/delivery/velox-spool/tests/delivery.rs) |
| DEL-06 | A failed write consumes the attempted bytes until the window resets. | [`window_resets_without_refunding_failed_attempts`](../../crates/delivery/velox-spool/src/write_budget.rs) |
| DEL-07 | A build without the native backend cannot claim a successful native send. | [`no_native_means_no_success`](../../crates/delivery/velox-zenoh-sys/src/lib.rs) |
| DEL-08 | A commit receipt must bind to the complete staged batch. | [`commit_profile_requires_one_canonical_receipt_bound_to_the_staged_batch`](../../crates/observability/velox-metrics-exporter/src/http_sink/tests/preflight.rs) |

For the positive native path, run [Zenoh-pico loopback](../validation.md#native-zenoh-pico). A passing default build only exercises the non-native configuration of that package.
