# Velox

Velox is a read-only edge telemetry laboratory for validating canonical observations, bounded interprocess communication, isolated rules and local evidence handling. Run it on a Linux development machine without connecting to a vehicle.

## Features

- Validate a canonical signal registry and export deterministic build artifacts.
- Replay synthetic observations from an immutable Linux snapshot with five independent readers.
- Evaluate observational WebAssembly (Wasm) rules under fuel, memory and epoch limits.
- Exercise guarded telemetry transport, Zstandard (Zstd) batches, and bounded local persistence.
- Verify signed offline release evidence without installing software or changing a vehicle's state.

The laboratory does not implement vehicle control, safety-rated execution, a production update installer or regulatory approval. All signal examples are synthetic.

## Quick start

Use Linux x86-64, Rust 1.100.1, a C compiler, Bash, OpenSSL 3 and Python 3.11 or later. The first dependency download and compilation may take several minutes.

From the repository root, download the locked dependencies, run the local replay and check its outputs:

```bash
cargo fetch --locked
scripts/run-local-lab.sh ./lab-output
python3 scripts/verify_lab_outputs.py ./lab-output
```

Use a new output directory for every run. The verification command reports four published observations and five independent consumer roles. Values that expire before inspection appear as stale and null, not as fresh readings.

Run the workspace and evidence-tool tests:

```bash
cargo test --locked --offline --workspace
python3 -m unittest discover -s scripts/tests -v
```

The default workspace does not require an installed Zenoh-pico library. Use the [native transport verification guide](docs/validation.md#native-zenoh-pico) to exercise the actual C FFI.

## Documentation

- [Architecture and data flow](docs/architecture.md)
- [Offline vehicle blueprint catalog](docs/vehicle-blueprint.md), [diagram renderer](docs/vehicle-blueprint-renderer.md), [revision comparison](docs/vehicle-blueprint-diff.md), and [blueprint evidence](docs/vehicle-blueprint-evidence.md)
- [Observation and artifact contracts](docs/contracts.md)
- [SDV observation capability profile](docs/sdv-observation-profile.md), [offline typed fixture contract](docs/typed-observation-contract.md), and [IDL selection review](docs/observation-idl-review.md)
- [Verification and benchmark results](docs/validation.md), [local lab CI](docs/ci-verification.md), and [advisory Evidence CI and reports](docs/evidence-ci.md)
- [Requirements-to-evidence traceability](docs/requirement-traceability.md) and [lab acceptance review](docs/lab-acceptance-review.md)
- [Local deployment profiles](docs/deployment.md)
- [Security boundaries and known gaps](docs/security.md)
- [Guarded telemetry and HTTP receipt policy](docs/guarded-egress.md)
- [Linux peer identity, clock evidence and recovery checks](docs/software-boundaries.md)
- [Verify NTS continuity, persistent Collector queues and restored batches](docs/time-retention.md)
- [Build and verify a signed inventory for a lab image](docs/image-evidence.md)
- [Third-party dependencies and licensing](THIRD_PARTY.md)

The [changelog](CHANGELOG.md) tracks changes to the laboratory. Review open issues or submit proposed changes through the repository's normal review process.

## License

No project-wide redistribution license has been selected. Third-party components retain their respective licenses; see [third-party notices](THIRD_PARTY.md).
