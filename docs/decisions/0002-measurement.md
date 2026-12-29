# 0002 — Preserve measurement evidence through finite replay

English / [한국어](0002-measurement.ko.md)

| Field | Value |
| --- | --- |
| Status | Accepted for the P0 implementation scope, 2026-12-29. The implementation remains subject to PR review. |
| Owner | Velox runtime maintainers |
| Scope | Synthetic Linux replay, SIG-02–05, RUN-01–03, PLT-01–02 |
| Evidence | [Baseline](https://github.com/brody-0125/velox/tree/a7e681300fb269beb274870167248b3ddb9ae901), [subscription tests](../../crates/runtime/velox-runtime/tests/subscription.rs) |

## Context

A newer disabled channel must withdraw an earlier zero reading. A duplicate
can arrive after expiry. If a device restarts and only one channel reports,
the other channel can retain a value from the old boot. Per-signal ordering
alone misses that restart.

## Decision

Adopt the [P0 contract](../measurement-replay.md) for a bounded host experiment.
Keep v1 numeric replay, ingestion TTL and its 64-byte IPC frame unchanged.
Use separate source and delivery records, explicit session admission, a
single subscription transition for readings and withdrawals, and separate
input and latest-state results. The session owns restart scope. The subscription
owns channel ordering, freshness and recovery. A finite adapter normalizes
values once. No additional dependency, catalog ID or remote export.

## Alternatives and consequences

A fourth v1 quality code breaks old validators. A separate metadata ring
requires atomic correlation during overwrite. Reusing a numeric placeholder
for absence lets clients mistake a failure for a stop. A second subscription
algorithm would diverge on timing and rate checks. Keep the richer path
local. Its bounded snapshots cost a scan of configured streams per event.
Neither live reader resynchronization nor hardware timing is qualified.

## Failure and rollback

Reject malformed files before emitting decisions. Consume a newer identified
withdrawal even if no usable value exists. Never downgrade metadata silently.
Disable the example or revert the implementation in reverse dependency order.
No stored data migration is required. Live IPC, persisted sessions and
changes to default TTL policy require a separate decision.
