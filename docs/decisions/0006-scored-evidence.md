# 0006 — Complete a local scored replay

English / [한국어](0006-scored-evidence.ko.md)

| Field | Value |
| --- | --- |
| Status | Proposed |
| Owner and date | Runtime maintainers, 2026-12-29 |
| Scope | Optional host example and local evidence. SIG-02, RUN-05, PLT-01–02 |
| Baseline | [a7e6813](https://github.com/brody-0125/velox/tree/a7e681300fb269beb274870167248b3ddb9ae901) |
| Implementation | [Capture and verification](../../scripts/scored_replay_evidence.py) |

## Context and options

A failed last event can leave a convincing prefix in stdout. Reader files alone do not bind the rule and input to an execution. Adding mandatory files to sealed v1 would invalidate past bundles. Use an opt-in, versioned directory for the scored schedule. Keep v1 and the ordinary measurement example unchanged.

## Decision and consequences

The receiver owns ordering, clock evidence and withdrawal. The scorer consumes only accepted, fresh, same-position deliveries. The writer validates a temporary bundle before reserving a fresh destination. Publish the completion marker last. On failure the destination may be absent or incomplete. Consumers require a matching marker and a balanced event ledger. Rule degradation is independent of completion. This costs local storage for replay inputs and outputs. No claim of fsync durability, authentication, actual sender loss, hardware timing or export.

## Verification and rollback

Follow [the runbook](../replay-verification.md#scored-run-evidence). Check that malformed tails produce no completed run, tampering fails verification and a trap records one transition. Disable this opt-in path to roll back. No existing reader or stored format needs migration.
