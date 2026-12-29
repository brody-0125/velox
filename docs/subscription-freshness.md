# Read-only subscription freshness

English / [한국어](subscription-freshness.ko.md)

Use `velox_runtime::subscription::Subscription` to track the latest
observation for one configured source and signal. The subscription returns
a value only when its upper capture-age bound is within the time-to-live
(TTL) and its recovery streak has reached the configured threshold.

## Use the subscription

Create one subscription per allowed source and signal pair. Set the exact
unit, inclusive finite value range, positive TTL in nanoseconds, and number
of consecutive good observations needed to expose a value. Set
`recovery_samples` to 3 for three-good recovery. You can also configure a
maximum rate in signal units per second.

Send each observation to `observe` with its source generation, sequence,
validity, unit, and capture evidence. The caller supplies a boot-clock
stamp and an uncertainty bound. Pass `None` for unknown uncertainty. A
zero bound is appropriate only when the caller can justify it, such as
in a synthetic test. The bound is not a claim about UTC clock accuracy.

Call `advance` on periodic clock ticks and before reading. It checks
expiry even if the source stops sending frames. The subscription does not
start a thread or schedule its own ticks.

| Result | Meaning |
| --- | --- |
| `NoData` | No observation or clock discontinuity has established a status. |
| `Unavailable` | A frame or clock check failed, or the sample expired. No value is exposed. |
| `Recovering` | Valid observations are arriving, but the streak is too short. No value is exposed. |
| `Fresh` | The value, source position, and conservative capture-age bounds are available. |

The first accepted observation starts the recovery streak. Expiry, a rejected
new observation, or a clock discontinuity clears it. A higher source
generation starts a new streak and may reset the sequence. Equal or older
positions do not refresh a value or count toward recovery. The watermark
advances for a matching newer position even if validation rejects the value.

The rate check compares the change in value against the shortest supported
elapsed time between capture intervals. If the intervals overlap or touch,
the subscription cannot verify a positive elapsed time and rejects that
rate check. The first good sample after a reset establishes a baseline.

## Verify the local behavior

Run the public API integration tests from the repository root after
fetching locked dependencies:

```sh
cargo test --locked --offline -p velox-runtime --test subscription
```

The tests cover quiet-source expiry, uncertainty, replay and generation
ordering, recovery, invalid values, and the optional rate check. The
watermark is in memory only. The caller must route observations, coordinate
monotonic source generations, supply bounded time evidence, and stop using
old clock epochs after a clock discontinuity.

This opt-in module does not change the observer CLI, the wire format, or the
existing ingest-only replay behavior. An ingest timestamp alone does not
establish capture age in this subscription. The tests use synthetic signals;
they do not qualify a vehicle source or establish safety or hardware
compliance.
