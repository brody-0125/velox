# Finite signal providers

English / [한국어](signal-providers.ko.md)

The [runtime](design/runtime.md) has two finite input boundaries. The existing
CLI accepts v1 JSON Lines. A separate [in-process API](../crates/runtime/velox-runtime/src/measurement.rs)
accepts typed sensor readings for measurement quality and embedded tests.
Only the compatibility test sends synthetic measurements through v1 preparation.

## Shared contract

| Boundary | Owner | Contract |
| --- | --- | --- |
| Source | Embedded adapter | Decode an `eit-source/1` sample. Supply a channel, positive sequence, unit and one result. No canonical ID or v1 quality code comes from the source. |
| Session | Fixture runner or session manager | Authorize the source and generation before any delay, duplication or reordering. Both start above zero. Channels of a source restart together. |
| Binding | `BoundSource::new` | Validate the registry YAML, declared version, channel, target, name, representation, unit and scale before capture. Reject empty sets and duplicate channels or targets. |
| Capture | `BoundSource::capture` | Pin the session, channel, original position and capture evidence. Preserve measurement failures. |
| Receipt | `BoundSource::receive` | Supply the first gateway boot stamp before downstream queuing. Reject another source, generation or unbound channel. Return a `Measurement` with `Position` and `FrameTime`. |
| Quality | Subscription owner | Compare positions per source and signal. Apply range, capture age and recovery rules. An accepted input does not necessarily expose a value. |

For a scheduled host replay, the runner owns the `measurement-replay/1`
manifest, admitted sessions and the ordered `eit-event/1` delivery or tick.
The provider receives the decoded sample and clock evidence. A tick has
no sample. The envelope parser and whole-source restart policy belong to
the receiver. A raw generation number cannot authorize a new session.

### Wheel reference

Registry 1.1 maps the following synthetic channels to float64 values in m/s.
Each uses an i32 reading with decimal exponent −3.

| Channel | Signal | Canonical name |
| --- | --- | --- |
| front_left | 105 | wheel_speed_fl_mps |
| front_right | 106 | wheel_speed_fr_mps |
| rear_left | 107 | wheel_speed_rl_mps |
| rear_right | 108 | wheel_speed_rr_mps |

A sample nested in a delivery can look like this.

```json
{"contract":"eit-source/1","channel":"front_left","sequence":1,"unit":"m/s","result":{"kind":"reading","raw":12500,"scale":-3,"accuracy":{"kind":"symmetric","bias":0,"deviation":3,"scale":-1}}}
```

The adapter supplies `RawResult::Reading` and `RawAccuracy::Symmetric`.
The value is 12.5 m/s. Bias is zero and deviation is 0.3 m/s.
Both conversions use their own exponent once. Accuracy can also be
`unknown` or `no_measurement_error`. Neither establishes clock precision.
The isolated GNSS fixture may convert GroundSpeed at −6 for local evaluation.
It cannot bind to vehicle speed 101, a wheel, VSS or v1 publication.

### Ordering and failures

The original key is (source, channel, generation, sequence). One active
binding per channel and target permits a subscription per (source, signal).
A confirmed restart replaces all bindings and invalidates all prior views
for that source, including silent channels. Reconnect alone does not
establish a restart. The session owner must retire old bindings and cached
views. A binding change requires a fresh session. Sequence exhaustion needs
a new generation. The local v1 frame sequence is independent.

| Condition | Outcome |
| --- | --- |
| Invalid configuration | Fail before reading a batch. |
| Unknown channel, zero sequence or mismatched session | Routing error. Do not update another stream. |
| Wrong unit or scale at a known position | Keep the position and report `Fault::Unit` or `Fault::Scale`. |
| Temporarily unavailable, disabled or invalid with a reason | Preserve a value-free event. The v1 equivalence fixture rejects the entire batch. |
| Duplicate or old withdrawal | The receiver must not revoke a newer reading or extend its TTL. |
| Newer withdrawal | Consume the position, clear the candidate and reset recovery. A corrected copy at the same position is a duplicate. |
| No traffic | Advance time independently of receipt. Unknown capture evidence stays unknown. |

The provider carries evidence. It owns no queue, subscription state,
persistent watermark or hardware driver. The [public handoff test](../crates/runtime/velox-runtime/tests/provider_contract.rs)
covers numeric receipt and expiry. The [module tests](../crates/runtime/velox-runtime/src/measurement/tests.rs)
cover value-free events through receipt. Applying them to a whole source
requires the quality receiver. Never manufacture a numeric observation
for a missing measurement.

## Replay compatibility

[JSONL decoding](../crates/runtime/velox-runtime/src/provider.rs) yields
fallible records. Only the end of the iterator means EOF.
[Batch preparation](../crates/runtime/velox-runtime/src/ingest.rs) validates
all rows and the count before sampling the boot clock. Both publishers
wait for all frames. The file limit remains 16 MiB. Sealed input accepts
up to 262,144 records and the named collector up to 1,000,000 before
applying its separate ring capacity. Failures after publication starts
can leave partial output.

The legacy schema, real zero, explicit STALE, INVALID precedence, ingestion
TTL, false time trust, 64-byte frame and reader interfaces remain unchanged.
A rich record has no automatic downgrade path. The [wheel tests](../crates/runtime/velox-runtime/tests/wheel_speed_replay.rs)
exercise both executables. On Linux with locked dependencies, run the following.

```sh
cargo test --locked --offline -p velox-runtime --lib
cargo test --locked --offline -p velox-runtime --test provider_contract --test wheel_speed_replay --test subscription
```
