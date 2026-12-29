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

Both profiles require the loaded registry version to match the manifest.
Each wheel takes its inclusive range and TTL from the same validated
`SignalLimits` used by v1. The receiver compares the TTL with the upper
capture-age bound. The v1 reader still compares it with ingestion age.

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

## Run and verify

Use the locked Linux toolchain and fetch dependencies once. From the repository root:

```sh
cargo run --locked --offline -p velox-runtime --example measurement_replay -- canonical_model/signals.yaml examples/measurement-replay.jsonl
cargo test --locked --offline -p velox-runtime --test measurement_replay
python3 tests/embedded/test_measurement_replay.py -v
```

The [example](../examples/measurement-replay.jsonl) reports two recovering
views for `7/front_left`, then 12.5 m/s with deviation 0.3 m/s. Disabling
the channel revokes the reading. The last tick does not produce a sample.
The [host suite](../tests/embedded/test_measurement_replay.py) builds the
Rust example and checks [the shared vectors](../tests/embedded/README.md)
plus synthetic E01–E19 and the malformed-file portion of E22.
E09 changes the admitted session in one receiver. No sender process is
started or restarted. E20–E21, live E22 and E23 need separate infrastructure.

## Compatibility and limits

The [provider handoff](signal-providers.md) reports scale faults for typed
input. The narrower host file format rejects an incorrect reading exponent
before routing. A wrong unit on a known channel reaches the subscription.
An input failure returns no trace. The CLI prints only after successful evaluation.
This does not provide atomic filesystem or pipe writes after evaluation.

| Limit | Fixture setting |
| --- | --- |
| Bytes | 16 MiB input, 16 MiB result, 16 KiB header and 4 KiB per event |
| State | 1–32 fixture sessions, up to four channels per source, 1–4,096 events |
| Time | Nanoseconds on sim-a or sim-b. Current uncertainty is required and can be null. |
| GNSS | Local GroundSpeed, 0–100 m/s and 100 ms TTL. Internal ID zero never enters the registry. |
| Ordering | The builder checks original order. Delivery gaps do not reset recovery until expiry. |

The receiver scans all configured views per event. Long schedules with many
sources may reach the output byte limit first. A quiet channel expires on a
tick or another delivery. A position consumed by a rejection cannot be fixed
by replaying the same sequence. A source restart removes sibling views without
inventing positions. The age interval on an expired view records the rejection
boundary, not a running timer. Replaying an older generation cannot revoke a
current reading.

Each row carries the event index and virtual time. For deliveries the session,
channel and sequence identify the input. The separate views map identifies the
last position for each source/channel. NoData has null quality. Recovering
and non-temporal failures project to INVALID. Expiry and a TTL straddled
by uncertainty project to STALE. Only Fresh projects to OK with a value.
Never treat an ignored input as a new sample just because the view is fresh.
