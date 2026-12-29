# Velox

**Building my own observability stack for vehicles and edge devices in Rust.**

Velox is a read-only edge observability runtime. It tracks the quality of vehicle signals and the health of the pipeline that processes them. You can run a synthetic replay on Linux without a vehicle or a telemetry backend.

## Why Velox?

A speed reading of zero can tell you that a vehicle has stopped. What should a consumer see if the last reading has expired, or if the sensor reports a value outside its range?

I started Velox to work through questions like these by building the runtime myself. I want to know when an observation is still usable, how much data a slow reader missed, and what to keep when local storage fills up.

## Quick start

Use Linux x86-64 with Rust 1.100.1, a C compiler, Bash, OpenSSL 3 and Python 3.11 or later. From the repository root, fetch the locked dependencies once and run the example in a **new** output directory.

```bash
cargo fetch --locked
scripts/run-local-replay.sh ./replay-output
python3 scripts/verify_replay_outputs.py --example ./replay-output
cat ./replay-output/sentinel.jsonl
```

The [example](examples/replay.jsonl) publishes four observations. Five independent readers process the same sealed snapshot. The verifier checks frame order, counts, local-only metrics and how the readers handle unusable values.

| Frame | Input | What to look for in `sentinel.jsonl` |
| --- | --- | --- |
| 1 | Speed of 10 m/s | The value is usable until its 100 ms ingestion TTL expires. |
| 2 | Steering angle of 0.25 rad | The same freshness rule applies. |
| 3 | Speed of 1,000 m/s | The registry rejects the value as `INVALID`. |
| 4 | Speed of 8 m/s, marked stale | The reader preserves the `STALE` status. |

Stale and invalid observations have a null value and a null rule score. Check `metrics.json` for the distribution of time since ingestion. The replay uses the local boot clock and sends no telemetry over the network.

## Design principles

| Principle | How Velox applies it |
| --- | --- |
| Read-only observation | The runtime exposes signals without issuing vehicle commands. |
| Explicit quality | The [registry](canonical_model/signals.yaml) defines signal units, ranges and freshness limits. |
| Independent readers | Each observer has its own cursor. The optional live ring reports overruns when a reader falls behind. |
| Resource limits | Wasm rules run with fuel, memory and epoch limits. The spool enforces a storage budget. |
| Local retention | The spool supports recovery. Transport acceptance alone does not authorize deleting a segment. |
| Transport independence | The same canonical signal definitions support local diagnostics and a read-only VSS projection. |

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

The [runtime architecture](docs/architecture.md) also covers the named POSIX ring for concurrent readers. OTLP over HTTP and native Zenoh-pico loopback have [separate verification paths](docs/validation.md#native-zenoh-pico). The default build works without a native Zenoh-pico installation.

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

Use the [package layout](docs/package-layout.md) to find the Rust module and tests behind a behavior.

- **Signals** — [Observation contracts](docs/contracts.md), [SDV profile](docs/sdv-observation-profile.md), [typed fixtures](docs/typed-observation-contract.md) and [IDL trade-offs](docs/observation-idl-review.md)
- **Vehicle configurations** — [Blueprint catalog](docs/vehicle-blueprint.md), [diagrams](docs/vehicle-blueprint-renderer.md), [revision comparison](docs/vehicle-blueprint-diff.md) and [evidence](docs/vehicle-blueprint-evidence.md)
- **Operations** — [Local deployment](docs/deployment.md), [Linux process boundaries](docs/software-boundaries.md), [guarded egress](docs/guarded-egress.md) and [time and retention](docs/time-retention.md)
- **Review** — [Security boundaries](docs/security.md), [image inventory](docs/image-evidence.md), [requirements traceability](docs/requirement-traceability.md) and [acceptance criteria](docs/runtime-acceptance-review.md)

## Project status

Velox is under active development. The current input is synthetic. Live CAN decoding, ECU integration and on-device performance validation remain future work. Velox provides no vehicle control, safety-rated execution or production update installer. Offline evidence does not authorize deployment.

See the [changelog](CHANGELOG.md) for changes to commands and artifacts.

## License

No project-wide redistribution license has been selected. Third-party components retain their respective licenses. See [third-party notices](THIRD_PARTY.md).
