# Capture time and clock evidence

English / [한국어](clock-evidence.ko.md)

The `velox_os_adapters::clock` module separates capture time from local ingest
time. It reports a bounded capture age only if the timestamps share a clock
epoch and the capture time is measured or has an explicit delay bound.

## Capture age

Use a unique domain ID each time you create a `ClockTracker`. Stamp times
from the same monotonic clock with that tracker. A `FrameTime` always contains
an ingest stamp and one of three capture-time inputs:

| Capture input | Meaning |
| --- | --- |
| `Measured` | A capture stamp with a symmetric uncertainty bound |
| `BoundedGatewayDelay` | Capture occurred within the supplied interval before ingest |
| `Unknown` | No capture stamp or defensible bound is available |

For example, if a frame was measured at 100 ns with 5 ns of uncertainty and
ingested at 120 ns, its age at 160 ns with 2 ns of uncertainty is 53–67 ns,
not the 40 ns since ingest. Use the upper bound when checking a maximum age.
The calculation rejects mixed clock epochs, future timestamps, and upper-bound
overflow. An unknown capture time never falls back to ingest time.

## Clock state

The caller supplies synchronization observations and their uncertainty bounds.
The tracker does not authenticate a clock source or infer synchronization from a
wall clock or an operating-system marker.

For Linux offload, the separate [host clock adapter](time-retention.md#decide-whether-to-send)
queries the protected chrony socket. Its NTS results cannot establish the
capture delay or the timestamp accuracy of an upstream sensor.

- `Synchronized`: A valid sample is within the configured freshness window.
  A fresh reference sample takes precedence over a network sample. Polling
  without a newer sample does not reset the age of the last sample.
- `Holdover`: The selected sample is no longer fresh, but its age and
  drift-adjusted uncertainty remain within the configured limits.
- `Unsynchronized`: No usable offset is available. A suspend-count change,
  boot-clock rewind, or expired holdover invalidates the previous epoch.
  Sample again using the new epoch before using the offset.

A source change or non-overlapping offset correction also changes the epoch.
The bounded history retains the original values of accepted observations, even
when later reports carry larger uncertainty. History exists only in memory.

## Verify the local contract

From the workspace root, run the clock tests:

```sh
cargo test --locked -p velox-os-adapters clock::tests
```

The fixtures cover missing capture time, mixed epochs, future timestamps,
arithmetic overflow, source selection, suspend and rewind, correction, and
holdover expiry. The module does not change the current wire format or connect
to a live synchronization service. These tests do not establish a measured
gateway delay bound, gPTP accuracy, a hardware watchdog, or target behavior
across real suspend and resume.
