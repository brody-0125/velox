# Host measurement replay contract

English / [한국어](measurement-replay.ko.md) · [ADR 0002](decisions/0002-measurement.md)

The test runner supplies a finite JSONL schedule. It can feed synthetic
records without an MCU. The receiver emits one local decision per event.
The input is independent of v1 replay, typed v2 fixtures and SHM.

## Version and identity

1. The first line declares contract `measurement-replay/1`, profile
   `wheel-reference` or `native-gnss-fixture`, registry_version `1.1`,
   recovery_samples and an ordered list of sessions. Each fixture session
   fixes session_id, source_id and generation before delays or duplication.
   A source is a group of channels that restart together. Generations
   increase per source. Reconnecting alone does not increment them.
2. Each following `eit-event/1` is a deliver or tick. Process event_index
   in strictly increasing order even if now_ns regresses. For a delivery,
   the complete session must match the manifest. A confirmed newer session
   invalidates all channels of that source on first routed delivery.
   Old sessions cannot revive a value. No persistence across receiver restarts.
3. A delivery contains an `eit-source/1` sample. Its key is source, channel,
   generation and positive sequence. Bind one channel per signal per source.
   A source cannot supply a canonical ID. Wheel channels front_left,
   front_right, rear_left and rear_right map to 105–108 in m/s at scale −3.
   GroundSpeed uses −6 in an isolated test profile. Never route it to 101.
4. A reading carries an i32 raw value, decimal scale and accuracy. Unknown
   accuracy, no measurement error and symmetric bias/deviation are distinct.
   Apply the error's own decimal scale. A temporarily unavailable, disabled
   or invalid sample carries no numeric value. EOF and silence have no sample.

## Decisions and time

Only fixture authority and a simulated clock are accepted. Capture is
measured with uncertainty, bounded by a gateway delay, or unknown.
Preserve ingest_ns through queue delay. Never infer capture from ingestion.
Only expose Fresh when maximum capture age is within the inclusive TTL
and recovery has completed. A range overlapping the TTL and certain expiry
both hide the value. Preserve the distinction in diagnostics.

Use one watermark per subscription. Consume a newer withdrawal or bad unit.
Ignore a duplicate or older position without refreshing the candidate.
Advance clocks on ticks and deliveries. Report input disposition separately
from current views. A tick has no input. Rejected and recovering samples
cannot be scored. The example never invokes Wasm, SHM, VSS or an exporter.

Unknown versions, bindings, sessions, extra fields or malformed records
reject the file with no decision output. Simulated measurement faults
are data. v1 rejects null and defers boot-clock sampling until all rows
validate. Its synthetic equivalence test only converts representable values.
