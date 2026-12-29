# 0004 Share numeric ingestion rules across readers

English / [한국어](0004-ingestion-quality.ko.md)

Proposed for maintainer review on 2026-12-29. Implementation accompanies this proposal.

## Context and options

At [#73](https://github.com/brody-0125/velox/pull/73), the runtime and VSS adapter both converted TTLs from milliseconds and classified frames. Separate copies can disagree at the boundary. Moving the rule into the runtime would require a new VSS dependency on the runtime and its Wasm host.

## Decision and consequences

Both readers already depend on canonical-validate. Add numeric range and ingestion TTL evaluation there. Pass scalar inputs so the package stays independent of IPC, Wasm and external mappings. Its public surface grows by a limits type and quality enum.

Keep validation and unknown-ID handling at the caller. A missing mapping still produces no projection. Preserve the runtime placeholder, VSS conversion checks and output labels. Readers may observe different ages. Subscription recovery uses capture evidence and stays separate, as do provider sessions and measurement quality.

No migration is required. To revert, restore both reader implementations together before removing the shared API.

## Verification

Run `cargo test --locked --offline -p velox-canonical-validate -p velox-runtime -p velox-vss-adapter`. Check [SIG-01 through SIG-05](../design/signals.md), TTL overflow, the exact TTL and one nanosecond later, invalid data after expiry, future timestamps and scaling at the upper endpoint. Use [paired replay](../validation.md#compare-replay-revisions) for host timings. It intentionally extends TTLs and cannot establish boundary correctness.
