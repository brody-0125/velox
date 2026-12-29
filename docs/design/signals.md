# Signals

English / [한국어](signals.ko.md)

[Design baseline](README.md) / [Source map](../package-layout.md#signals)

A consumer needs to distinguish a stopped vehicle from a missing speed measurement. The registry defines what a number means. The runtime decides whether that measurement is still usable when a reader sees it.

## From input to projection

1. [Canonical validation](../../crates/signals/velox-canonical-validate/src/lib.rs) checks stable IDs, ranges and the listen-only model. The [YAML reader](../../crates/signals/velox-canonical-validate/src/yaml.rs) bounds input to 1 MiB and applies structural limits. External projection keys stay outside this registry.
2. The runtime [catalog](../../crates/runtime/velox-runtime/src/catalog.rs) resolves a replay ID and normalizes its value. An unknown ID or malformed quality code stops the entire replay before publication. A known signal outside its range produces an invalid frame. Readers expose a null value for that frame, even if the stored placeholder is zero.
3. The [VSS adapter](../../crates/signals/velox-vss-adapter/src/lib.rs) reads frames through shared IPC, consults the host boot clock and applies the [overlay](../../adapters/vss/canonical_to_vss.yaml). Conversion is one-way. Changing a VSS path does not allocate another numeric ID.
4. A separate [contract validator](../../crates/signals/velox-contracts/src/lib.rs) checks event fields for the [delivery path](delivery.md). It does not decode replay records. The guard checks payload integrity and offload eligibility.

## Shared ingestion rules

Both readers load [SignalLimits](../../crates/signals/velox-canonical-validate/src/quality.rs) from each relevant definition. The runtime checks every signal. VSS looks up mapped entries only. After frame validation and lookup, each reader supplies its own read time. The evaluator rejects clock regression, gives invalid data precedence over expiry and returns the ingestion age. The adapter can still reject an unrepresentable conversion. [ADR 0004](../decisions/0004-ingestion-quality.md) explains the boundary.

## Boundary example

The [registry](../../canonical_model/signals.yaml) defines speed 101 in m/s with an inclusive range of 0–100 and an ingestion TTL of 100 ms. For an initially eligible sample without clock regression, the following outcomes apply before any unit conversion.

| Input | Reader age | Quality | Exposed value |
| --- | --- | --- | --- |
| 0 | 100 ms | OK | 0 |
| 0 | 101 ms | STALE | null |
| 1,000 | 101 ms | INVALID | null |
| 8, already stale | 1 ms | STALE | null |

Invalidity takes precedence over expiration. Ingestion age alone cannot bound sensor capture age. The [subscription API](../subscription-freshness.md) requires additional timing evidence. The [typed v2 fixtures](../typed-observation-contract.md) have a separate validator and do not extend the v1 runtime input.

[Channel bindings](../signal-providers.md#wheel-reference) preserve wheel position and reject GNSS ground speed as vehicle speed, even when both use m/s.

## Invariants

| ID | Behavior to preserve | Regression test |
| --- | --- | --- |
| SIG-01 | The registry rejects duplicate signal names and ranges with equal or reversed endpoints. If both errors occur, it reports each once. | [`rejects_duplicate_name_alone`](../../crates/signals/velox-canonical-validate/src/lib.rs), [`rejects_equal_or_reversed_range`](../../crates/signals/velox-canonical-validate/src/lib.rs), [`rejects_duplicate_and_invalid_range`](../../crates/signals/velox-canonical-validate/src/lib.rs) |
| SIG-02 | Reject a malformed record before publishing any valid prefix. | [`replay_rejects_null_and_missing_without_publishing_the_valid_prefix`](../../crates/runtime/velox-runtime/tests/wheel_speed_replay.rs) |
| SIG-03 | Keep range endpoints and the TTL boundary inclusive. | [`replay_age_and_range_limits_are_inclusive`](../../crates/runtime/velox-runtime/tests/wheel_speed_replay.rs) |
| SIG-04 | A stale, invalid or future frame cannot project as a valid reading. | [`stale_invalid_and_future_never_project_as_ok`](../../crates/signals/velox-vss-adapter/src/lib.rs) |
| SIG-05 | An event with untrusted time cannot expose a UTC timestamp. | [`valid_untrusted_time_has_no_utc`](../../crates/signals/velox-contracts/src/lib.rs) |
