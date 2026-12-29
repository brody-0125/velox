# Changelog

English / [한국어](CHANGELOG.ko.md)

The format is based on [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Changed

- Cargo packages now live under five directories by responsibility. Update manifest paths in external tooling. Package and executable names are unchanged.
- Run the local example with `scripts/run-local-replay.sh` and check it with `python3 scripts/verify_replay_outputs.py --example` followed by the output directory. Update external callers to the new paths. The Cargo examples are now `build_replay_wasm` and `build_replay_aot`.
- Use the `velox-runtime` image and entrypoint. See [deployment](docs/deployment.md) for the volume, agent and service settings. Existing volumes are not moved automatically.
- Use `read_config_yaml`, `parse_config_yaml` and `Metadata.env_id` in Rust. The serialized environment field and the v1 retention chain remain unchanged.
- Use `runtime_contract_coverage`, `VELOX-EV` and `VELOX-REQ` for new reports. Historical CI comparisons and offline verification still recognize the preceding artifact formats.
- Expanded the synthetic local numeric catalog while keeping VSS projection coverage separate from the catalog inventory.
- Clarified local shared-memory generation and loss-accounting behavior, transport and persistence limits, and scope-specific verification evidence.
- Separated ordinary CI verification from advisory evidence collection and added revision provenance and optional compiler-artifact caching without replacing correctness checks.
- Distinguished local evidence, example criteria and independent acceptance review.
- Updated documentation navigation and labeled historical verification totals separately from the verified main and follow-up candidate CI snapshots.

### Added

- [Design baseline](docs/design/README.md), [decision records](docs/decisions/README.md) and [Korean companion guides](README.ko.md).
- [Clock and retention checks](docs/time-retention.md) for every active NTS source, optional remeasurement after the journal write, mTLS commit receipts, restored backups and a real Collector outage. Upgrade journal readers before writers can emit `clock-expired`.
- [Offline history verification](docs/time-retention.md#verify-the-complete-history-offline) checks all closed checkpoints against the sender inventories. An expired time grant during envelope validation now yields a local audit without UTC.
- [One-way clock delay](docs/time-retention.md#delay-one-direction-between-the-time-endpoints) and a [delayed Collector restore into Jaeger](docs/time-retention.md#query-traces-after-a-delayed-queue-restore) with separate checks for event age and storage duration.
- Sealed Linux replay, per-message peer credentials, measured NTS clock evidence and authenticated HTTP offload.
- Atomic HTTP outbox, durable duplicate suppression, receipt reconciliation and interruption tests.
- Per-image SPDX inventory, offline container replay and independent signature checks for runtime review.
- Baseline GNU/Linux amd64 AOT compilation and pinned replay fixture hashes checked before replay and during offline verification.
- Scoped offline blueprint evidence receipts, explicit baseline comparison and independent CI artifacts.
- Deterministic blueprint revision comparisons with independent coverage, semantic and evidence changes.
- Deterministic offline blueprint SVG and accessible HTML views with separate optional layout hints.
- Independently versioned offline vehicle blueprint catalog, synthetic profiles and deterministic reference validation.
- Canonical signal validation, deterministic artifact generation and finite offline replay.
- Bounded SPSC/SPMR shared-memory transport, distinct local consumers and Wasm observation rules.
- Guarded telemetry transport, Zstd dictionary training, local spool and OpenTelemetry support.
- Native Zenoh-pico loopback FFI, VSS read-only projection and offline release-evidence verification.
- Reproducible local tests, benchmarks, deployment examples and offline evidence packaging.
- Local observation clock metadata, freshness and lifecycle evidence, with explicit local-only scope.
- Versioned evidence bundles, synthetic review-gate records, and a scoped diagnostic JSONL compatibility manifest.
- Versioned SDV observation capability profile, independent offline typed fixtures, and a Python-based IDL compatibility comparison. These additions do not implement a new runtime data format.
- Scoped runtime requirements-to-evidence traceability, with distinct evidence statuses and explicit unverified external criteria.
- Independent generated Rust and Java reader compatibility experiment, including measured typed relay behavior alongside the existing Python results.
- CI comparison of the committed observation profile with independently normalized catalog artifacts and negative drift controls.
- Advisory Evidence CI with machine-readable state, standalone HTML and Markdown reports, and conditional historical performance comparisons.

### Fixed

- Reject missing or non-string blueprint catalog revision identifiers even when both inputs agree.

### Security

- Update the signing library to ed25519-dalek 3 with curve25519-dalek 5.1 in the lockfile (RUSTSEC-2026-0620). Replace the deprecated YAML stack (RUSTSEC-2024-0449) with a [bounded, single-document reader](docs/contracts.md#registry-and-projection-yaml).
- Restrict guarded subjects to the telemetry and audit namespaces, reject duplicate JSON names and check service authorization against the subject.
- Keep untrusted observations off remote transports, bind compressed gateway requests to their fallback records and require explicit HTTP trace receipts. See [migration and receipt rules](docs/guarded-egress.md).
- Pair gateway frames with their original batch or a clone. A separate flush of identical observations has its own receipt.
- Reject unsafe envelope fields, untrusted-clock remote sessions, unauthorized native paths, replayed audit evidence and mismatched signed artifacts.
- Keep synthetic fixture keys, local observation and regulatory or safety qualification outside production trust and control boundaries.
