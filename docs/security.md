# Security boundaries and known gaps

English / [한국어](security.ko.md)

This guide lists the checks that Velox enforces during local replay and in its optional transport paths. It is not a qualified vehicle operating system, and production use requires a separate safety and security assessment.

## Enforced runtime boundaries

- The finite collector reads canonical replay files. The registry and projection overlay share a [bounded YAML profile](contracts.md#registry-and-projection-yaml).
- The signal sentinel gives a guest no WASI, host imports or vehicle-control API.
- The host applies fuel, memory and epoch interruption limits. A trapped guest is quarantined; no vehicle rollback or reboot occurs.
- [Guarded egress](guarded-egress.md) accepts only telemetry or audit subjects and unambiguous JSON. Remote sends require time trust for every observation. Native Zenoh-pico also checks current session trust and allows TCP loopback only.
- The HTTP exporter stages the entire batch before transfer. After validating the receipt, it asks the spool to replace the pending record atomically. Off-host requests require mutual TLS and measured time evidence.
- The [Linux runtime](software-boundaries.md) uses sealed replay by default and provides an opt-in service gate bound to live child processes.
- Offline release evidence requires signature, artifact hash, compatibility and replay validation before inspection. It never installs the artifact.
- Local canary evaluation produces a recommendation for review. It never selects vehicles, advances a release ring or pushes a deployment.

The local AOT fixture generator uses a publicly known test signing key. Do not add that key to a production compiler trust store. The native WebAssembly artifact loader assumes an operator-trusted compiler, not merely an arbitrary signed native binary.

## Application and operating-system gaps

| Boundary | Current limitation |
|---|---|
| Shared memory | Finite replay seals the snapshot and uses private cursors. Manual POSIX ring exercises still require cooperating owners and explicit lease management. Never grant an untrusted process that account. |
| Freshness | The [NTS tests](time-retention.md#pause-one-contributing-server) pause each of two servers separately. They also cover time expiry during admission and remeasurement after staging. The emulated references share the host clock. Actual sensor timing, distributed synchronization and target deadlines still need measurement. |
| Spool | HTTP receipts and pending attempts survive restart on the primary filesystem. The [offline history check](time-retention.md#verify-the-complete-history-offline) compares every closed backup with the sender inventory and checks continuity across recovery. Production storage, independent checkpoint custody and exactly-once delivery remain unproven. |
| Trace retention | [Delayed delivery to Jaeger](time-retention.md#query-traces-after-a-delayed-queue-restore) checks whether old traces remain queryable after queue recovery. Bound the time spent in queues, active storage and backups separately. Query expiry alone cannot establish deletion. |
| Transport | No production authenticated Zenoh or cellular path, no SOME/IP/DDS, no live KUKSA broker. |
| Trust and privacy | The synthetic gate and loopback examples accept harness inputs. The Linux gate pins local processes. Field sensor identity, compromised peers and free-text privacy remain outside its scope. |
| Release | [Signed image evidence](image-evidence.md) uses an ephemeral test key. HSM trust, field key rotation, secure boot and deployment authority remain external. |
| Safety | No ASIL qualification, safety MCU, physical fault isolation or real-time deadline assurance. |

The examples do not contain proprietary signal definitions, vehicle identifiers, raw video, private production keys or actual field evidence. A source-derived requirements gap assessment should stay separate from a public-safe implementation repository.
