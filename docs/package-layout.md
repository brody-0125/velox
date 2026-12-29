# Package layout

English / [한국어](package-layout.ko.md)

Start with the behavior you want to change. The [architecture guide](architecture.md) shows how processes exchange data. This guide maps that behavior to the Rust packages, source modules and tests that implement it.

| Change | Start here | Check the boundary |
| --- | --- | --- |
| Add a signal | [Registry validation](#velox-canonical-validate) | [Runtime quality](#velox-runtime) and [VSS mapping](#velox-vss-adapter) |
| Investigate an expired reading | [Runtime](#velox-runtime) | [Clock evidence](#velox-os-adapters) and [subscription freshness](subscription-freshness.md) |
| Diagnose a missing frame | [Shared memory](#velox-shm-ipc) | [Reader lifecycle](observer-lifecycle.md) and [metrics](#velox-metrics-ns) |
| Change rule execution limits | [Wasm host](#velox-wasm-host) | [Sentinel integration](#velox-runtime) |
| Change what gets sampled | [Sampling](#velox-metrics-ns) | [Local replay](#velox-runtime) also uses the sampler |
| Change what may leave the device | [Egress guard](#velox-egress-guard) | [Event contracts](#velox-contracts) and [bridge](#velox-bridge) |
| Investigate a failed upload | [HTTP sink](#velox-metrics-exporter) | [Persistent outbox](#velox-spool) and [receipt policy](guarded-egress.md) |
| Change a local transport | [Bridge](#velox-bridge) | [Native Zenoh-pico](#velox-zenoh-sys) has a separate build |
| Change link selection | [Bearer arbiter](#velox-bearer-arbiter) | [OS measurements](#velox-os-adapters) |
| Review offline compatibility | [OTA audit](#velox-ota-audit) | [Image evidence](image-evidence.md) is collected separately |

## Directory decisions

The [workspace](../Cargo.toml) groups packages by responsibility under [crates](../crates). The directories have no Cargo manifests of their own. Cargo package names, binary names and Rust import paths remain stable. Use the following map when updating scripts that refer to files directly.

| Directory | Responsibility | Packages |
| --- | --- | --- |
| [signals](../crates/signals) | Signal definitions, contracts and projections | [`velox-canonical-validate`](#velox-canonical-validate), [`velox-contracts`](#velox-contracts), [`velox-vss-adapter`](#velox-vss-adapter) |
| [runtime](../crates/runtime) | Replay processes, shared frames and rules | [`velox-runtime`](#velox-runtime), [`velox-shm-ipc`](#velox-shm-ipc), [`velox-wasm-host`](#velox-wasm-host) |
| [observability](../crates/observability) | Metrics, trace context, sampling and export | [`velox-metrics-ns`](#velox-metrics-ns), [`velox-metrics-exporter`](#velox-metrics-exporter) |
| [delivery](../crates/delivery) | Guarded transport, local storage and native integration | [`velox-bridge`](#velox-bridge), [`velox-spool`](#velox-spool), [`velox-egress-guard`](#velox-egress-guard), [`velox-zenoh-sys`](#velox-zenoh-sys) |
| [platform](../crates/platform) | Host observations, bearer decisions and offline policy checks | [`velox-os-adapters`](#velox-os-adapters), [`velox-bearer-arbiter`](#velox-bearer-arbiter), [`velox-ota-audit`](#velox-ota-audit) |

| Location | What belongs here |
| --- | --- |
| Package `src/lib.rs` and sibling modules | Library API and implementation. Start with a private module for a new concern within one package. |
| Package `src/bin/` | Executable entry points. Keep existing binary names stable across supervisors, tests and container builds. |
| Package `tests/`, `examples/`, `benches/` | Integration tests, runnable Cargo examples and benchmarks. Unit tests may also live beside the implementation. |
| [canonical_model](../canonical_model), [contracts](../contracts), [adapters](../adapters), [blueprints](../blueprints) | Shared signal definitions, record schemas, external mappings and synthetic vehicle configurations. |
| [examples](../examples), [tests/diff](../tests/diff), [experiments](../experiments) | Replay inputs and Wasm source, cross-package golden comparisons and independent experiments. |
| [scripts](../scripts), [deploy](../deploy), [release/examples](../release/examples) | Build and verification commands, deployment profiles and example review inputs. |

Introduce a separate package when consumers need a distinct dependency set, feature selection or native build boundary. A directory move also affects compile-time fixture paths, [benchmark inputs](../scripts/evidence_ci.py) and [image source hashes](../scripts/image_build.py). Check those references in the same change.

## Signals

[Design and regression checks](design/signals.md)

### velox-canonical-validate

[`lib.rs`](../crates/signals/velox-canonical-validate/src/lib.rs) validates signal definitions and generates deterministic artifacts. [`quality.rs`](../crates/signals/velox-canonical-validate/src/quality.rs) extracts numeric limits and evaluates ingestion quality for runtime and VSS. [`yaml.rs`](../crates/signals/velox-canonical-validate/src/yaml.rs) bounds YAML input and handles parsing. [`bin/canonical_validate.rs`](../crates/signals/velox-canonical-validate/src/bin/canonical_validate.rs) exposes the validator as a command.

Start with [signals.yaml](../canonical_model/signals.yaml) for ranges and units. Keep VSS names and conversions in the [mapping file](../adapters/vss/canonical_to_vss.yaml). Use [`examples/normalize_fixture_yaml.rs`](../crates/signals/velox-canonical-validate/examples/normalize_fixture_yaml.rs) to inspect parsed fixture data.

### velox-contracts

[`unique_json.rs`](../crates/signals/velox-contracts/src/unique_json.rs) rejects repeated JSON members. [`lib.rs`](../crates/signals/velox-contracts/src/lib.rs) checks relationships between event fields such as clock trust, UTC timestamps and privacy flags. These checks establish envelope consistency. The [egress guard](#velox-egress-guard) decides whether a particular message may be sent.

### velox-vss-adapter

[`lib.rs`](../crates/signals/velox-vss-adapter/src/lib.rs) applies the VSS overlay, including scale and offset, to validated frames. [`bin/vss_adapter.rs`](../crates/signals/velox-vss-adapter/src/bin/vss_adapter.rs) reads frames and writes the local projection. Check [`tests/local_projection.rs`](../crates/signals/velox-vss-adapter/tests/local_projection.rs) when changing mappings. A projection does not create a new canonical signal.

## Runtime

[Design and regression checks](design/runtime.md)

### velox-runtime

[`lib.rs`](../crates/runtime/velox-runtime/src/lib.rs) re-exports the public API. [`catalog.rs`](../crates/runtime/velox-runtime/src/catalog.rs) loads signals and applies the shared ingestion rules. [`observation.rs`](../crates/runtime/velox-runtime/src/observation.rs) applies Wasm scoring to eligible values.

[`cli.rs`](../crates/runtime/velox-runtime/src/cli.rs) parses arguments and prepares replay. The [observer loop](../crates/runtime/velox-runtime/src/cli/observer.rs) attaches the reader, tracks losses and writes output. It handles diagnostic output and spool appends directly. [Sentinel](../crates/runtime/velox-runtime/src/cli/observer/sentinel.rs) records quarantine and scores. [Metrics](../crates/runtime/velox-runtime/src/cli/observer/metrics.rs) aggregates frames and emits one summary.

| Entry point | Responsibility |
| --- | --- |
| [velox_runtime](../crates/runtime/velox-runtime/src/bin/velox_runtime.rs) | Dispatch CLI commands, including sealed replay and cleanup |
| [rt_collector](../crates/runtime/velox-runtime/src/bin/rt_collector.rs) | Publish a finite input to a named ring |
| [signal_sentinel](../crates/runtime/velox-runtime/src/bin/signal_sentinel.rs) | Evaluate signal rules |
| [metrics_exporter](../crates/runtime/velox-runtime/src/bin/metrics_exporter.rs) | Summarize ingestion age and sampling decisions locally |
| [spool_writer](../crates/runtime/velox-runtime/src/bin/spool_writer.rs) | Write observations to local storage |
| [local_diag_cli](../crates/runtime/velox-runtime/src/bin/local_diag_cli.rs) | Emit canonical diagnostic records |

- [`provider.rs`](../crates/runtime/velox-runtime/src/provider.rs) decodes JSONL. [`ingest.rs`](../crates/runtime/velox-runtime/src/ingest.rs) prepares v1 batches. [`measurement.rs`](../crates/runtime/velox-runtime/src/measurement.rs) binds channels for the [shared provider contract](signal-providers.md).

- [`cli/sealed_replay.rs`](../crates/runtime/velox-runtime/src/cli/sealed_replay.rs) seals the input once and runs five readers in sequence. The VSS binary comes from a [different package](#velox-vss-adapter).
- [`lifecycle.rs`](../crates/runtime/velox-runtime/src/lifecycle.rs) tracks readiness and recovery. [`subscription.rs`](../crates/runtime/velox-runtime/src/subscription.rs) separately tracks usable values for one source and signal. A ready process can still have stale data.
- [`tests/offline_runtime.rs`](../crates/runtime/velox-runtime/tests/offline_runtime.rs) exercises processes. [`tests/wheel_speed_replay.rs`](../crates/runtime/velox-runtime/tests/wheel_speed_replay.rs) checks signal identity and input rejection. [`tests/subscription.rs`](../crates/runtime/velox-runtime/tests/subscription.rs) checks freshness policy.

The default features include `jit` and `aot`. The [container](../Dockerfile) uses an AOT-only runtime. The [golden vector example](../crates/runtime/velox-runtime/examples/phase3_vectors.rs) uses audit and contract APIs through development dependencies.

### velox-shm-ipc

[`lib.rs`](../crates/runtime/velox-shm-ipc/src/lib.rs) gates Linux IPC modules on platform and atomic support. [`traced_frame.rs`](../crates/runtime/velox-shm-ipc/src/traced_frame.rs) defines the shared frame. [`sealed.rs`](../crates/runtime/velox-shm-ipc/src/sealed.rs) handles immutable Linux snapshots. [`spmr_ring.rs`](../crates/runtime/velox-shm-ipc/src/spmr_ring.rs) implements bounded in-process rings, while [`posix_spmr.rs`](../crates/runtime/velox-shm-ipc/src/posix_spmr.rs) handles named Linux mappings, reader leases and generation changes.

Use [`tests/sealed_process.rs`](../crates/runtime/velox-shm-ipc/tests/sealed_process.rs) for snapshot handoff and [`tests/posix_process.rs`](../crates/runtime/velox-shm-ipc/tests/posix_process.rs) for process coordination. The [ring benchmark](../crates/runtime/velox-shm-ipc/benches/ring_hot_path.rs) measures in-process operations.

### velox-wasm-host

[`lib.rs`](../crates/runtime/velox-wasm-host/src/lib.rs) exports the host and artifact verification APIs. [`pooled_host.rs`](../crates/runtime/velox-wasm-host/src/pooled_host.rs) manages Wasmtime execution, limits and fault handling. [`aot.rs`](../crates/runtime/velox-wasm-host/src/aot.rs) checks compiled artifacts before loading. [`reload_guard.rs`](../crates/runtime/velox-wasm-host/src/reload_guard.rs) records per-revision rule telemetry. The runtime decides which observation to score. Check [`tests/aot_profile.rs`](../crates/runtime/velox-wasm-host/tests/aot_profile.rs) and the [runtime process test](../crates/runtime/velox-runtime/tests/aot_runtime.rs) together.

## Observability

[Design and regression checks](design/observability.md)

### velox-metrics-ns

[`sampling.rs`](../crates/observability/velox-metrics-ns/src/sampling.rs) decides whether to drop, batch or emit a span immediately.

[`lib.rs`](../crates/observability/velox-metrics-ns/src/lib.rs) exports the metric and tracing primitives. [`histogram.rs`](../crates/observability/velox-metrics-ns/src/histogram.rs) records latency distributions. [`observability.rs`](../crates/observability/velox-metrics-ns/src/observability.rs) provides fault counters and a compact histogram. [`otel_ctx.rs`](../crates/observability/velox-metrics-ns/src/otel_ctx.rs) carries trace context and [`trace_ring.rs`](../crates/observability/velox-metrics-ns/src/trace_ring.rs) buffers trace events. The shared IPC frame uses trace context without taking on HTTP delivery.

### velox-metrics-exporter

[`lib.rs`](../crates/observability/velox-metrics-exporter/src/lib.rs) coordinates ring draining and pending output. [`otlp_json.rs`](../crates/observability/velox-metrics-exporter/src/otlp_json.rs) builds OTLP JSON. [`export_pipeline.rs`](../crates/observability/velox-metrics-exporter/src/export_pipeline.rs) connects sampling to guarded dispatch. [`http_sink.rs`](../crates/observability/velox-metrics-exporter/src/http_sink.rs) and [`http_sink/receipt.rs`](../crates/observability/velox-metrics-exporter/src/http_sink/receipt.rs) handle HTTP delivery and receipt checks.

The exporter re-exports the sampler at the package root and under `adaptive_sampler`. Runtime code imports it directly from metrics-ns. Check [`http_sink/tests/preflight.rs`](../crates/observability/velox-metrics-exporter/src/http_sink/tests/preflight.rs) and the [retention probe](../crates/observability/velox-metrics-exporter/examples/retention_probe.rs) for transport changes.

[writer.rs](../crates/observability/velox-metrics-exporter/src/http_sink/writer.rs) owns the optional HTTP journal thread, bounded admission and writer metrics. See [writer tests](../crates/observability/velox-metrics-exporter/src/http_sink/tests/writer.rs).

## Delivery

[Design and regression checks](design/delivery.md)

### velox-bridge

[`lib.rs`](../crates/delivery/velox-bridge/src/lib.rs) defines guarded events, batching, dispatch and the `TelemetrySink` interface. [`zstd_batch.rs`](../crates/delivery/velox-bridge/src/zstd_batch.rs) implements dictionary compression. [`local_transport.rs`](../crates/delivery/velox-bridge/src/local_transport.rs) manages bounded local lanes. [`local_access.rs`](../crates/delivery/velox-bridge/src/local_access.rs) checks asserted roles, while [`peer_gate.rs`](../crates/delivery/velox-bridge/src/peer_gate.rs) checks the actual sender of a Linux datagram. Compare [`tests/local_access.rs`](../crates/delivery/velox-bridge/tests/local_access.rs) with [`tests/peer_gate.rs`](../crates/delivery/velox-bridge/tests/peer_gate.rs) when changing identity handling.

### velox-spool

[`lib.rs`](../crates/delivery/velox-spool/src/lib.rs) manages the persistent queue, segments, directory locking and atomic writes. [`write_budget.rs`](../crates/delivery/velox-spool/src/write_budget.rs) limits writes. [`compressed_spool.rs`](../crates/delivery/velox-spool/src/compressed_spool.rs) manages compressed frames. [`delivery.rs`](../crates/delivery/velox-spool/src/delivery.rs) records outbox attempts and receipts. The HTTP sink interprets a response and the spool persists the resulting state. Verify restart behavior in [`tests/delivery.rs`](../crates/delivery/velox-spool/tests/delivery.rs).

### velox-egress-guard

[`lib.rs`](../crates/delivery/velox-egress-guard/src/lib.rs) checks concrete keys, namespaces, payload limits and envelope facts. It distinguishes local staging from permission to send remotely. Exercise [`tests/remote_policy.rs`](../crates/delivery/velox-egress-guard/tests/remote_policy.rs) and the [bridge boundary tests](../crates/delivery/velox-bridge/tests/egress_boundary.rs) when changing a rule.

### velox-zenoh-sys

[`lib.rs`](../crates/delivery/velox-zenoh-sys/src/lib.rs) exposes the session API, validates configuration, decodes batches and implements the bridge sink. The `ffi` feature activates [build.rs](../crates/delivery/velox-zenoh-sys/build.rs) and the [C shim](../crates/delivery/velox-zenoh-sys/csrc/zenoh_shim.c). Follow the [native setup](validation.md#native-zenoh-pico) before running [`tests/native_loopback.rs`](../crates/delivery/velox-zenoh-sys/tests/native_loopback.rs). A default build does not exercise the native library.

## Platform

[Design and regression checks](design/platform.md)

### velox-os-adapters

[`lib.rs`](../crates/platform/velox-os-adapters/src/lib.rs) reads host state, including power and link observations. [`clock.rs`](../crates/platform/velox-os-adapters/src/clock.rs) tracks clock epochs, uncertainty and sample age. [`host_clock.rs`](../crates/platform/velox-os-adapters/src/host_clock.rs) gathers Linux clock evidence without adjusting the host clock. See [`examples/clock_evidence.rs`](../crates/platform/velox-os-adapters/examples/clock_evidence.rs) and [time and retention checks](time-retention.md).

### velox-bearer-arbiter

[`lib.rs`](../crates/platform/velox-bearer-arbiter/src/lib.rs) defines `LinkObservation` and applies signal thresholds, hold times, power state and cellular quotas to select a bearer state. Change switching policy and its unit tests here. Change how the host obtains those inputs in [OS adapters](#velox-os-adapters).

### velox-ota-audit

[`lib.rs`](../crates/platform/velox-ota-audit/src/lib.rs) verifies manifests and records audit state. [`local_policy.rs`](../crates/platform/velox-ota-audit/src/local_policy.rs) handles signed read-only policy revisions. [`compatibility_report.rs`](../crates/platform/velox-ota-audit/src/compatibility_report.rs) checks target and rollback dependencies offline. The [policy tests](../crates/platform/velox-ota-audit/src/local_policy/tests.rs) and [compatibility tests](../crates/platform/velox-ota-audit/src/compatibility_report/tests.rs) cover separate decisions. Neither path installs software.

## Check a package change

Run these commands from the repository root after the [initial setup](../README.md#quick-start). Substitute the package you changed.

```bash
cargo test --locked --offline -p velox-spool
cargo tree --locked --offline -e normal -i velox-spool --workspace
cargo tree --locked --offline -p velox-runtime -e normal
```

The reverse tree identifies downstream users of the spool. The forward tree shows normal runtime dependencies. Neither includes development-only edges. Run the [workspace checks](../README.md#verification) when shared contracts, features or public APIs change.

When adding or moving a package, update its section here and its link in the [architecture index](architecture.md#workspace-modules). Keep behavioral guarantees and benchmark results in their linked guides.

### Measurement replay source map

The [contract](measurement-replay.md) links the example and shared fixtures.
The [receiver](../crates/runtime/velox-runtime/src/measurement/replay.rs)
decodes [source records](../crates/runtime/velox-runtime/src/measurement/wire.rs),
checks [session admission](../crates/runtime/velox-runtime/src/measurement/session.rs)
and projects [stream views](../crates/runtime/velox-runtime/src/measurement/stream.rs).
The existing subscription owns ordering, freshness and recovery.
