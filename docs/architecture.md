# Architecture and data flow

English / [한국어](architecture.ko.md)

Velox maintains a transport-independent canonical registry. The replay executable validates the entire JSON Lines input before publication. It timestamps each frame using the local boot clock. It does not decode raw CAN or connect to an ECU.

## Default replay

The [quick start](../README.md#quick-start) invokes `velox_runtime sealed`.
The supervisor validates the entire input and writes one immutable snapshot
before starting any observer. It passes a descriptor on standard input to
each child, waits for that child to finish, then starts the next reader.
Readers keep private cursors. A slow process can delay the next one and
allow a signal to expire, but cannot overwrite the sealed frames.

| Process | Output | Purpose |
| --- | --- | --- |
| Supervisor | `collector.json` | Published count, IPC mode and clock trust |
| Signal sentinel | `sentinel.jsonl` | Quality and Wasm rule score |
| Spool writer | `spool.jsonl` | Local persistence records |
| Metrics exporter | `metrics.json` | Ingestion age histogram and processed count |
| Diagnostics | `diag.jsonl` | Canonical observations |
| VSS adapter | `vss.jsonl` | Projected vehicle signals |

## Named shared memory

The standalone `rt_collector` publishes to a named POSIX single-producer,
multiple-reader (SPMR) ring. This path supports overlapping processes and
has different loss semantics from the sealed replay. Each reader holds its
own lease and cursor. Signal rules and metrics consume the same frames
without modifying payloads. See [reader lifecycle](observer-lifecycle.md)
and [wheel speed replay](local-wheel-signal-catalog.md) for examples.

## Workspace modules

See [direct dependencies](design/README.md#direct-package-dependencies) for Cargo relationships and the [decision log](decisions/README.md) for changes to the workspace structure.

| Package | Responsibility |
|---|---|
| [`velox-canonical-validate`](package-layout.md#velox-canonical-validate) | Canonical validation, stable signal IDs and artifact export |
| [`velox-contracts`](package-layout.md#velox-contracts) | Cross-field event validation |
| [`velox-egress-guard`](package-layout.md#velox-egress-guard) | Concrete key and scrubbed-envelope checks |
| [`velox-bearer-arbiter`](package-layout.md#velox-bearer-arbiter) | Observed link, power and quota policy decisions |
| [`velox-os-adapters`](package-layout.md#velox-os-adapters) | Linux boot clock and injectable operating-system observations |
| [`velox-spool`](package-layout.md#velox-spool) | Bounded segmented persistence, fallback and recovery |
| [`velox-bridge`](package-layout.md#velox-bridge) | Guarded events, batching and Zstd dictionary compression |
| [`velox-metrics-ns`](package-layout.md#velox-metrics-ns) | Atomic histograms, trace context, sampling and trace ring |
| [`velox-metrics-exporter`](package-layout.md#velox-metrics-exporter) | Export pipeline, OTLP JSON and resilient HTTP sink |
| [`velox-shm-ipc`](package-layout.md#velox-shm-ipc) | In-process and Linux POSIX SPSC/SPMR rings |
| [`velox-wasm-host`](package-layout.md#velox-wasm-host) | Bounded Wasmtime execution and verified native artifact loading |
| [`velox-ota-audit`](package-layout.md#velox-ota-audit) | Offline signature, digest, compatibility and replay checks |
| [`velox-vss-adapter`](package-layout.md#velox-vss-adapter) | Canonical-to-VSS read-only local projection |
| [`velox-zenoh-sys`](package-layout.md#velox-zenoh-sys) | Optional native Zenoh-pico loopback transport |
| [`velox-runtime`](package-layout.md#velox-runtime) | Finite replay and independent observer executables |

## Interprocess communication

The logical frame is 64 bytes, aligned to 64 bytes. A ring slot also stores a version and atomic words, so it occupies more space than the frame. The POSIX ring uses an odd/even version check to reject torn snapshots. Revision 4 aligns payload slots to a page boundary.

Single producer, single consumer (SPSC) mode rejects the newest write when full. SPMR mode overwrites the oldest retained entry so a slow reader cannot block the producer. A reader reports its cumulative overrun delta on successful delivery. Its process-local last-reported value does not survive reader restart.

Separate open file description (OFD) locks coordinate cooperating Linux processes. A producer can resume the existing generation or explicitly start a new generation without replacing the object. After a generation change, each consumer must rebind before reading again. No consumer can acquire a duplicate slot lease through the API. Consumers map the payload read-only and the shared control page read/write. This protects the adapter's payload mapping, not the object from other descriptors opened by the same owner. All processes must cooperate. See [POSIX payload permissions](posix-payload-permissions.md) for the revision 5 migration, loss counters, and test boundaries.

## Observation quality and time

Each registry entry defines a signal ID, unit, numeric range and time to live (TTL) measured from ingestion. An unknown signal ID or malformed record stops replay before publication. An out-of-range reading for a known signal produces a frame with invalid quality. Consumers emit null for stale or invalid data.

The replay timestamps represent local ingestion, not the sensor's measurement time. Velox never synthesizes a UTC timestamp from boot time. The local replay marks time as untrusted; its metrics do not go to an external sink.

## Optional transport path

The bridge validates plaintext before creating a guarded event or compressed batch. A [guarded event](guarded-egress.md) may still be local-only. Remote sends require trusted observation time throughout the batch. The native transport also rechecks the caller's current clock status. Native session configuration accepts only TCP loopback.

The OpenTelemetry Protocol (OTLP) HTTP sink is a separate library path for standard OTLP JSON. Local HTTP tests confirm request serialization and partial-rejection handling. The custom Zenoh batch frame is not an OTLP wire format.

A transport success indicates acceptance by the documented local library or HTTP endpoint, not durable delivery by a downstream store. Persistent fallback does not delete segments based on transport success.
