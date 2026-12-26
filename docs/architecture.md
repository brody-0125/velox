# Architecture and data flow

Velox maintains a transport-independent canonical registry. The offline replay executable accepts canonical JSON Lines records, adds a local monotonic ingestion timestamp and publishes a validated frame. It does not decode raw CAN or connect to an ECU.

## Laboratory pipeline

```mermaid
flowchart LR
  A[Canonical registry and replay file] --> B[rt_collector]
  B --> C[POSIX SPMR ring]
  C --> D[Signal sentinel]
  C --> E[Metrics exporter]
  C --> F[Spool writer]
  C --> G[VSS adapter]
  C --> H[Local diagnostics]
  D --> I[Local audit files]
  E --> I
  F --> I
  G --> J[Local JSON Lines]
  H --> J
```

The single producer, multiple reader (SPMR) ring lets consumers progress independently. Each reader holds its own lease and cursor. Signal rules and metrics consume the same observations without modifying the payload. The sample executable writes local output only.

## Workspace modules

| Module | Responsibility |
|---|---|
| `velox-canonical-validate` | Canonical validation, stable signal IDs and artifact export |
| `velox-contracts` | Cross-field event validation |
| `velox-egress-guard` | Concrete key and scrubbed-envelope checks |
| `velox-bearer-arbiter` | Observed link, power and quota policy decisions |
| `velox-os-adapters` | Linux boot clock and injectable operating-system observations |
| `velox-spool` | Bounded segmented persistence, fallback and recovery |
| `velox-bridge` | Guarded events, batching and Zstd dictionary compression |
| `velox-metrics-ns` | Atomic histograms, trace context and trace ring |
| `velox-metrics-exporter` | Sampling, OTLP JSON and resilient HTTP sink |
| `velox-shm-ipc` | In-process and Linux POSIX SPSC/SPMR rings |
| `velox-wasm-host` | Bounded Wasmtime execution and verified native artifact loading |
| `velox-ota-audit` | Offline signature, digest, compatibility and replay checks |
| `velox-vss-adapter` | Canonical-to-VSS read-only local projection |
| `velox-zenoh-sys` | Optional native Zenoh-pico loopback transport |
| `velox-runtime` | Finite replay and independent observer executables |

## Interprocess communication

The logical frame is 64 bytes, aligned to 64 bytes. The shared slot is larger because it stores a version and atomic words. The POSIX ring uses an odd/even version check to reject torn snapshots. Revision 4 aligns payload slots to a page boundary.

Single producer, single consumer (SPSC) mode rejects the newest write when full. SPMR mode overwrites the oldest retained entry so a slow reader cannot block the producer. A reader reports its cumulative overrun delta on successful delivery. Its process-local last-reported value does not survive reader restart.

Separate open file description (OFD) locks coordinate cooperating Linux processes. A producer can resume the existing generation or explicitly start a new generation without replacing the object. After a generation change, each consumer must rebind before reading again. No consumer can acquire a duplicate slot lease through the API. Consumers map the payload read-only and the shared control page read/write. This protects the adapter's payload mapping, not the object from other descriptors opened by the same owner. All processes must cooperate. See [POSIX payload permissions](posix-payload-permissions.md) for the revision 5 migration, loss counters, and test boundaries.

## Observation quality and time

A registry entry defines a signal ID, unit, example numeric range and ingestion time to live (TTL). The collector converts invalid input to an explicit invalid quality rather than a valid zero. Consumers emit null for stale or invalid data.

The replay timestamps represent local ingestion, not the sensor's measurement time. Velox never synthesizes a UTC timestamp from boot time. The local replay marks time as untrusted; its metrics do not go to an external sink.

## Optional transport path

The bridge validates plaintext before creating a guarded event or compressed batch. A [guarded event](guarded-egress.md) may still be local-only. Remote sends require trusted observation time throughout the batch. The native transport also rechecks the caller's current clock status. Native session configuration accepts only TCP loopback.

The OpenTelemetry Protocol (OTLP) HTTP sink is a separate library path for standard OTLP JSON. Local HTTP tests confirm request serialization and partial-rejection handling. The custom Zenoh batch frame is not an OTLP wire format.

A transport success indicates acceptance by the documented local library or HTTP endpoint, not durable delivery by a downstream store. Persistent fallback does not delete segments based on transport success.
