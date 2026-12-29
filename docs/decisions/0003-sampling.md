# 0003 Share deterministic sampling in metrics-ns

English / [한국어](0003-sampling.ko.md)

Proposed for maintainer review on 2026-12-29. The implementation accompanies this proposal.

## Context and options

At [#73](https://github.com/brody-0125/velox/pull/73), the offline metrics reader depended on the exporter solely for three sampler types. Keeping that dependency brings the HTTP pipeline into the normal build graph. A new crate would add a package for a policy whose only workspace input is already in metrics-ns.

## Decision and consequences

Place the policy beside its trace context. Limit it to selection and the existing priority reasons. Keep event construction, clock checks and delivery in their callers. This exposes policy to other metrics-ns consumers, so avoid adding transport dependencies there.

Keep both exporter import paths through re-exports. No stored data or feature changes are needed. To revert, restore the original module, runtime dependency, lockfile edge and imports together.

## Verification

Check [OBS-02 and OBS-04](../design/observability.md) and the [fixed trace cases](../../crates/observability/velox-metrics-exporter/tests/sampling.rs). Compare `cargo tree --locked -p velox-runtime -e normal` before and after. Reachable internal dependencies fall from 11 to 7. Development dependencies still include contracts. Use the [paired replay](../validation.md#compare-replay-revisions) to assess execution separately.
