# Velox

English / [한국어](README.ko.md)

Velox is a read-only edge observability runtime for vehicles and embedded Linux devices. Written in Rust, it tracks vehicle signal quality, limits resource use, and stores telemetry locally for recovery after interruptions.

Follow the [quick start](#quick-start) to replay synthetic signals on Linux without a vehicle or a telemetry backend.

## Why Velox?

A speed of `0 m/s` can mean the vehicle has stopped. If a sample expires or falls outside the allowed range, reporting zero would hide the problem. Velox preserves the reason in `quality` and returns `null` for the unusable value.

In a data collection pipeline for a software-defined vehicle (SDV) or an IoT device, processing delays can cause readings to expire. Compare the distribution of time since ingestion in `metrics.json` with the freshness limits in the [signal registry](canonical_model/signals.yaml).

## Quick start

Use Linux x86-64 with Rust 1.100.1, a C compiler, Bash, OpenSSL 3 and Python 3.11 or later. From the repository root, fetch the locked dependencies once. Choose a fresh output path for every run. The script creates the directory and refuses an existing one.

```bash
cargo fetch --locked
scripts/run-local-replay.sh ./replay-output
python3 scripts/verify_replay_outputs.py --example ./replay-output
cat ./replay-output/sentinel.jsonl
```

The [example](examples/replay.jsonl) contains four observations. Five readers process the same sealed snapshot in sequence. The verifier compares the frame order in the four JSON Lines files and checks the metrics count. It also checks that the sentinel and the COVESA Vehicle Signal Specification (VSS) adapter suppress unusable values.

| Frame | Input | What to look for in `sentinel.jsonl` |
| --- | --- | --- |
| 1 | Speed of 10 m/s | The value is usable until its 100 ms ingestion TTL expires. |
| 2 | Steering angle of 0.25 rad | The same freshness rule applies. |
| 3 | Speed of 1,000 m/s | The collector publishes the frame with quality `INVALID`. |
| 4 | Speed of 8 m/s, marked stale | The reader preserves the `STALE` status. |

Compare frames 3 and 4 in `sentinel.jsonl`. Both have `null` for `value` and `score`, but `quality` distinguishes `INVALID` from `STALE`. The first two frames can also expire before a reader reaches them. Velox measures freshness from local ingestion time.

## Design principles

| Principle | How Velox applies it |
| --- | --- |
| Read-only observation | The runtime exposes signals without issuing vehicle commands. |
| Explicit quality | The registry defines signal units, ranges and freshness limits. |
| Independent readers | Each observer has its own cursor. The optional named ring reports overruns when a reader falls behind. |
| Resource limits | The WebAssembly (Wasm) host sets fuel, memory and execution time limits for rules. The local spool enforces a storage budget. |
| Local retention | The spool can recover segments after an interruption. A successful send alone does not trigger deletion. |
| Transport independence | Diagnostics and the read-only VSS adapter share signal definitions. The [VSS mapping](adapters/vss/canonical_to_vss.yaml) converts speed from m/s to km/h for `Vehicle.Speed`. |

## Architecture

The [replay supervisor](crates/runtime/velox-runtime/src/cli/sealed_replay.rs) validates the input, seals the frames in a Linux `memfd` and runs each observer in turn.

```mermaid
flowchart TD
  A[JSON Lines] --> B[Validate signals]
  R[Signal registry] --> B
  B --> C[Sealed snapshot]
  C --> D[Wasm sentinel]
  C --> E[Metrics]
  C --> F[Spool writer]
  C --> G[VSS adapter]
  C --> H[Diagnostics]
```

The default replay runs locally and sends no telemetry over the network. For concurrent readers, see the [named POSIX ring](docs/architecture.md#named-shared-memory).

### Optional transports

- The [metrics exporter](docs/architecture.md#optional-transport-path) sends OpenTelemetry Protocol (OTLP) JSON over HTTP. Local tests cover partial rejection by the receiver.
- The [native Zenoh-pico build](docs/validation.md#native-zenoh-pico) supports TCP loopback tests with a separate batch format. The default build needs no native Zenoh library.

## Engineering notes

- [When zero is a valid reading](docs/engineering-notes.md#when-zero-is-a-valid-reading)
- [What a slow reader can miss](docs/engineering-notes.md#what-a-slow-reader-can-miss)
- [When it is safe to reclaim storage](docs/engineering-notes.md#when-it-is-safe-to-reclaim-storage)

## Verification

```bash
cargo test --locked --offline --workspace
python3 -m unittest discover -s scripts/tests -v
```

See [verification and benchmarks](docs/validation.md), [runtime CI](docs/ci-verification.md) and [advisory reports](docs/evidence-ci.md) for tested revisions, optional checks and measurement limits.

## Documentation

The [design baseline](docs/design/README.md) links package dependencies and invariants to regression tests. [Architecture decisions](docs/decisions/README.md) explain changes to those boundaries.

Follow [Learning Rust through the Velox design](docs/velox-rust-patterns.md) for 17 examples that connect design decisions to Rust code and regression tests.

Use the [package layout](docs/package-layout.md) to find the Rust module and tests behind a behavior. When updating a guide, keep commands and detailed procedures in English. Update the adjacent Korean companion in the same change and link lengthy procedures to their English sections.

| Task | Guides |
| --- | --- |
| Define signals | [Observation contracts](docs/contracts.md), [SDV profile](docs/sdv-observation-profile.md), [typed fixtures](docs/typed-observation-contract.md) and [IDL trade-offs](docs/observation-idl-review.md) |
| Compare configurations | [Blueprint catalog](docs/vehicle-blueprint.md), [diagrams](docs/vehicle-blueprint-renderer.md), [revision comparison](docs/vehicle-blueprint-diff.md) and [evidence](docs/vehicle-blueprint-evidence.md) |
| Operate the runtime | [Local deployment](docs/deployment.md), [Linux process boundaries](docs/software-boundaries.md), [guarded egress](docs/guarded-egress.md) and [time and retention](docs/time-retention.md) |
| Review evidence | [Security boundaries](docs/security.md), [image inventory](docs/image-evidence.md), [requirements traceability](docs/requirement-traceability.md) and [acceptance criteria](docs/runtime-acceptance-review.md) |

## Project status

Velox is under active development. The current input is synthetic. Live CAN decoding, ECU integration and on-device performance validation remain future work. Velox provides no vehicle control, safety-rated execution or production update installer. Offline evidence does not authorize deployment.

See the [changelog](CHANGELOG.md) for changes to commands and artifacts.

## License

No project-wide redistribution license has been selected. Third-party components retain their respective licenses. See [third-party notices](THIRD_PARTY.md).
