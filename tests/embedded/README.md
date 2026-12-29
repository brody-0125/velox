# Embedded integration fixtures

English / [한국어](README.ko.md)

The [schedule builder](../../scripts/embedded_contract.py) fixes the host input
for Signal Provider, Measurement Quality and the embedded test runner. It owns
fixture identity and delivery order. The provider owns channel conversion.
The runtime owns ordering, freshness and recovery. These synthetic files
do not exercise a board or an Ariel OS process.

## Reproduce

From the repository root, run the standard-library tests and the Rust
integration test after fetching locked dependencies.

```sh
python3 -m unittest discover -s scripts/tests -p test_embedded_contract.py -v
cargo test --locked --offline -p velox-runtime --test embedded_contract
```

Both suites run under existing workspace CI. Python rebuilds both files byte
for byte. The [Rust test](../../crates/runtime/velox-runtime/tests/embedded_contract.rs)
plays the numeric wheel trace against the public subscription API. The GNSS
withdrawal vector is an input for the richer receiver. The existing numeric
API cannot express an absent reading.

## Contract v1

Each UTF-8 JSONL file starts with one measurement-replay/1 header. It selects
registry 1.1, a profile, a positive recovery count and ordered fixture sessions.
A source groups channels that restart together. Bind session_id to a positive
source_id and generation before injection. Admit increasing generations per
source. Reconnection alone keeps the same session. Register each original
once, starting at sequence 1 per channel and generation. Drop, duplicate or
reorder by delivering references to originals. A delayed delivery retains
the original source, generation, sequence and capture evidence.

| Boundary | Required behavior |
| --- | --- |
| eit-source/1 | A channel, sequence, unit and one result. The sender cannot choose a canonical ID. Only reading carries signed i32 raw, scale and accuracy. Unknown accuracy, no measurement error and symmetric error are distinct. Bias and deviation use the error scale. Disabled, temporarily unavailable and invalid have no number. |
| wheel-reference | front_left, front_right, rear_left and rear_right bind to 105, 106, 107 and 108 respectively. Values use m/s and exponent −3. |
| native-gnss-fixture | GroundSpeed uses m/s and exponent −6. Keep it local to this test profile. Never assign 101, change the registry or publish to VSS. |
| eit-event/1 | Process deliver and tick in event_index order, including clock regressions. Deliver carries the admitted session, original sample, capture, ingress time and simulation basis. Tick has no input. Preserve ingress time across queue residence. |
| Time | Use measured capture with epoch and uncertainty, a known gateway delay bound, or unknown. Never substitute ingress for missing evidence. A null current uncertainty differs from zero. The maximum age may equal the TTL. |
| Decisions | Record input disposition independently of current state. A newer withdrawal consumes its position and clears the prior value. A confirmed newer source session fences all its channels on first routed delivery. Only Fresh exposes a number. |
| Errors | Reject malformed finite inputs before producing decisions. Pass identified unit faults and future timestamps to the receiver for rejection. Do not fill missing values with zero or silently downgrade to numeric v1. |

The builder admits at most 32 sessions, 4,096 originals, 4,096 scheduled
events and 4,096 bytes per event. Only sim-a and sim-b are virtual clock domains. These are test limits. This fixture
contract leaves default replay, the 64-byte frame and IPC unchanged.

## Hand-checked expectations

* [Restart](restart.jsonl) (E09, E18). A/3 exposes 12.5 m/s. B/1 starts
  recovery. A/4 arrives late and leaves recovery at 1/3. B/3 exposes 8 m/s.
  The tick at 220 ms is exactly at the 100 ms TTL. The duplicate one ns
  later is both a duplicate input and an expired view.
* [Withdrawal](withdrawal.jsonl) (E13). The physical value is 12.5 m/s and
  the error deviation is 0.3 m/s. Position 4 withdraws the value. Only
  position 7 completes the next three-reading recovery. No score or number
  should be exposed at positions 4–6.

## Native sender

On Linux x86-64 with Rust 1.100.1, laze 0.1.39 and Ninja, check out
ariel-os/ariel-os at 00b3173a5c2bdb04f1f416473c759adb948e1cf5.
Run `bash tests/embedded/build-native.sh /path/to/ariel-os /tmp/velox-eit`
with a fresh output path, then `python3 tests/embedded/smoke.py /tmp/velox-eit`.
The task uses host stdin for synthetic GroundSpeed triggers and emits EIT1
records on stdout. The smoke test checks real Ariel OS Sample metadata,
including unknown availability and disabled channels. No physical GNSS is used.

## Two-process fault suite

Build the sender above and the [test receiver](receiver/README.md). Run
`python3 tests/embedded/integration.py /tmp/velox-eit /tmp/receiver /tmp/new-traces`.
The output directory must be new. Each case has an independent pair of
processes. The host passes actual Native output through Schedule to the
Velox receiver and waits for one decision before proceeding. In E09 it
kills the first sender after capture, starts another process and releases
the delayed old sample while keeping the receiver alive.

| Cases | Assertions |
| --- | --- |
| E01–04 | Recovery, valid zero, range rejection, inclusive TTL and late delivery |
| E05–08 | Single and burst loss, duplicate before and after expiry, reordering |
| E09–12 | Restart fencing, unknown/future/foreign time, uncertainty and clock regression |
| E13–16 | Withdrawal, corrected duplicate, routing, unit error, late capture and bounded age |
| Extra | Disabled channel, queue residence and a one-nanosecond gap beyond the recovery boundary |

Every case runs three times. Each run compares incremental decisions to
finite replay and hand-written expectations, then checks repetition against
the first run. Trace files contain real process IDs, sender records, injected
events, decisions and end counts. Times, units under fault, losses and
generation assignments are controlled by the harness. This suite measures
logical behavior with virtual time. It does not measure real transport latency,
power loss, persistent receiver recovery or multi-reader IPC.
