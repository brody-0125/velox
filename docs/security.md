# Security boundaries and known gaps

Velox is designed to exercise observation boundaries in a local laboratory. It is not a qualified vehicle operating system, and production use requires a separate safety and security assessment.

## Enforced laboratory boundaries

- The finite collector reads canonical replay files. The registry and projection overlay share a [bounded YAML profile](contracts.md#registry-and-projection-yaml).
- The signal sentinel gives a guest no WASI, host imports or vehicle-control API.
- The host applies fuel, memory and epoch interruption limits. A trapped guest is quarantined; no vehicle rollback or reboot occurs.
- [Guarded egress](guarded-egress.md) accepts only telemetry or audit subjects and unambiguous JSON. Remote sends require time trust for every observation. Native Zenoh-pico also checks current session trust and allows TCP loopback only.
- The HTTP exporter distinguishes local retention, preflight refusal and uncertain delivery. It requires a bounded JSON receipt for endpoint acceptance.
- Offline release evidence requires signature, artifact hash, compatibility and replay validation before inspection. It never installs the artifact.
- Local canary evaluation produces a recommendation for review. It never selects vehicles, advances a release ring or pushes a deployment.

The local AOT fixture generator uses a publicly known test signing key. Do not add that key to a production compiler trust store. The native WebAssembly artifact loader assumes an operator-trusted compiler, not merely an arbitrary signed native binary.

## Application and operating-system gaps

| Boundary | Current limitation |
|---|---|
| Shared memory | The same owner can map both data and metadata pages read/write. Distinct protected pages, a privileged manager and generation-aware rebind are absent. |
| Freshness | Observers calculate age since ingestion. Distributed capture timestamps, uncertainty compensation and autonomous absence timers are absent. |
| Spool | Each local writer has a bounded queue; persistent sink acknowledgment and durable cursor recovery across interruptions are not implemented. |
| Transport | No production authenticated Zenoh or cellular path, no SOME/IP/DDS, no live KUKSA broker. |
| Trust and privacy | Session and event trust are supplied by the harness. A subject check and named-field filter cannot establish provenance or anonymize arbitrary content. |
| Release | No HSM installation trust, live key rotation, vehicle installation, secure boot or signed binary SBOM. |
| Safety | No ASIL qualification, safety MCU, physical fault isolation or real-time deadline assurance. |

The examples do not contain proprietary signal definitions, vehicle identifiers, raw video, private production keys or actual field evidence. A source-derived requirements gap assessment should stay separate from a public-safe implementation repository.
