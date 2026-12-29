# Catalog-backed wheel speeds for the local runtime

English / [한국어](local-wheel-signal-catalog.ko.md)

The canonical registry now includes linear speed for all four wheel corners.
This change adds three float64 signals to finite offline replay; it does not
add a CAN decoder or a vehicle binding.

## Canonical registry 1.1

| Signal ID | Canonical name | Quantity |
| --- | --- | --- |
| 105 (unchanged) | `wheel_speed_fl_mps` | Front-left wheel linear speed |
| 106 | `wheel_speed_fr_mps` | Front-right wheel linear speed |
| 107 | `wheel_speed_rl_mps` | Rear-left wheel linear speed |
| 108 | `wheel_speed_rr_mps` | Rear-right wheel linear speed |

The observation unit is m/s. The added signals use an inclusive 0–100 m/s
example validation range and a 100 ms freshness budget measured from local
ingestion. Those limits match the existing front-left example signal; neither
is an OEM operating limit, sampling period, or safety threshold.
IDs 101–105 and their definitions remain unchanged.

The [pinned community decoder source][dbc] and catalog receive-only
aggregates support separate wheel corners for limited IONIQ 5 and EV6
samples. The source's decoded linear km/h values divide by 3.6 to obtain
canonical m/s. A wheel's linear speed is not fused vehicle speed; do not
average wheels into `vehicle_speed_mps` or infer slip here. The source
aggregates are not independent reference measurements and do not verify
coverage across model years, trim, market, or firmware. The GV70 catalog
binding references a missing decoded receipt, so that binding remains on
hold even though separate header counts exist. No raw DBC, captured log,
byte layout, or identifying record is included here.

## Replay quality and target projection

A replay input is already normalized; the collector does not look up raw
invalid codes. Use `quality: 2` with a numeric placeholder to model an
invalid source observation without claiming a specific OEM sentinel.
A genuine numeric zero with `quality: 0` remains valid when fresh. Explicit
staleness or ingestion age beyond the freshness budget yields
`STALE` and a null consumer value; invalid or out-of-range samples yield
`INVALID` and a null consumer value. The existing f64 input parser rejects
null, missing and Boolean replay values before publishing any frames.
No conversion to a valid zero is attempted for these input errors.

Pair a registry and VSS overlay with exactly matching
`signal_registry_version`: use the prior 1.0 pair together or the new
1.1 pair together. The overlay format stays at 1.0 and its target stays at
VSS 4.2. Both canonical-to-VSS mappings remain unchanged. The adapter skips
all four wheel signals: [VSS 4.2 describes wheel angular speed][vss], and a
linear observation cannot be converted to angular speed without a verified
wheel-specific radius model. No fallback maps wheel speed to `Vehicle.Speed`.

## Deferred signal families

| Family | Reason to defer | Evidence required before adding a signal |
| --- | --- | --- |
| Steering rate and yaw rate | Units, sign convention, axis and sentinel behavior are not resolved for the relevant variants. An unsigned rate field is not a signed physical derivative. | Immutable source revision; separate source and normalized units; verified sign, range, missing-code behavior and sample applicability. |
| Driver braking and override | Driver braking is a Boolean candidate and override is a source code, not an enum contract or ADAS state. Numeric 0 alone cannot represent missing. | Source-specific truth table or enum with an unknown-reserved case; typed quality and replay-to-consumer validation. |
| Battery or connected-service fields | Pack voltage, cell temperatures, state of charge, odometer and range use different sources, conventions and clocks. Existing battery entries are synthetic, not vehicle bindings. | Verified source scope, dimensional unit, invalid-code and freshness rules. Keep REST, diagnostic and passive bus provenance separate. |
| Wide counters, incident and trajectory observations | The current replay uses f64 and cannot preserve all integers above 2^53. Public crash reports and longitudinal trajectories are independent evidence, not runtime signals or control state. | Explicit exact integer representation, reset/rollover policy; a separate data contract for offline reports or trajectories. |

Use a separately versioned typed envelope before adding Boolean, enum, or
exact counter values. Bind a stable ID to its value type, units, source
revision and applicability. Keep value validity separate from freshness;
distinguish missing, source-invalid and reserved codes before reaching the
ring. A collector must reject mismatched types, and each consumer must
preserve typed value and quality or explicitly reject that type. Validate
the in-process wire, local diagnostics, spool, and external projections
together. During migration, version the ring layout as well as the registry
and bind consumers to a matching layout; retain the old numeric path until
explicit compatibility tests pass. Add an external target mapping only
after checking the target's released semantics and allowed value type.

## Verify the replay path

Run the Linux shared-memory integration tests and VSS compatibility checks:

```sh
cargo test --locked -p velox-runtime --test wheel_speed_replay
cargo test --locked -p velox-vss-adapter
```

The replay test invokes `rt_collector` and `local_diag_cli` with the
[synthetic fixture](../examples/replay-wheel-speeds.jsonl). It uses a longer
test-only freshness window to avoid dependence on process startup time; a
separate deterministic check asserts the unmodified 100 ms threshold.
These tests do not connect to a vehicle, exercise vehicle diagnostics,
transmit CAN, or qualify a vehicle or safety function.

[dbc]: https://github.com/commaai/opendbc/tree/4b203ff5d1ad867de127de6b27382ba73e6e31a7/opendbc/dbc
[vss]: https://github.com/COVESA/vehicle_signal_specification/releases/tag/v4.2
