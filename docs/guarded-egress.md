# Guarded telemetry and receipt policy

English / [한국어](guarded-egress.ko.md)

This contract applies to the synthetic replay. A local record, permission to
send, acceptance by a library and an HTTP receipt answer different questions.
None establishes durable downstream storage.

## Decisions at each boundary

| ID | Decision | Required behavior on failure |
| --- | --- | --- |
| EG-01 | Check the subject and envelope before creating a `GuardedEvent`. | Do not start or flush a batch, call a sink or retain rejected bytes in the denial audit. |
| EG-02 | At the local service gate, require the subject, priority and provisioned role to agree. | Record a typed denial before looking up the service or touching the queue clock. |
| EG-03 | Check observation time trust at offload, including every member of a compressed batch. Zenoh also needs a currently trusted session. | Keep untrusted observations local. A later clock change cannot upgrade an older observation. |
| EG-04 | Bind the compressed gateway request to the batch used for receipts and fallback. | Reject a mismatched pair before HTTP I/O. |
| EG-05 | Accept only an unambiguous trace receipt. | Preserve checked events locally with uncertain delivery. Never automatically replay a partial response. |
| EG-06 | For the opt-in commit profile, bind the receipt to the complete staged request. | Keep the original journal on an ordinary or inconsistent reply. Check storage separately. |

### EG-01. Staging a record

Use a lowercase namespace, `telemetry` or `audit`, followed by one or more
nonempty components separated by `/` or `.`. Each component contains only
ASCII letters, digits, underscores and hyphens. The whole key is at most
256 bytes. Private names such as `raw_can` and `private_key` also match
camel-case and hyphenated spellings in subjects and nested fields. Examples
include `telemetry/speed`, `telemetry.speed` and `audit/health`.
`telemetry/velox/batch/v1` is reserved for native compressed frames.
`telemetry/local-time` is for boot-relative observations only.

The envelope must fit within 256 KiB and satisfy the
[guarded event contract](contracts.md#guarded-event). Compare decoded JSON
member names within each object, including objects in arrays. Reject a
repeated name even if its values agree or one spelling uses a Unicode
escape. A name can occur in distinct objects. This rule avoids relying on
which member a downstream JSON reader retains
([RFC 8259, section 4](https://www.rfc-editor.org/rfc/rfc8259#section-4)).

Producers call `velox_bridge::encode_envelope` before admission. Hash the
UTF-8 compact serialization of the recursively sorted JSON object with
only the top-level `checksum_sha256` removed. Use Rust `serde_json` with
`float_roundtrip` for this local profile. Compare lowercase hex. Older
body-only digests must be migrated at the producer. A digest detects
changes and provides no proof of sender identity.

A rejection by the forwarding handler can write a rate-limited audit
record with a fixed reason, byte count and boot time. It never copies the
submitted key or payload into that record. The check cannot identify a
secret deliberately placed in a permitted free-text field.

### EG-02. Publishing to a local service

| Namespace | Priority | Caller | Required service |
| --- | --- | --- | --- |
| `telemetry` | `NormalTelemetry` | Telemetry producer | Telemetry sink |
| `audit` | `CriticalAudit` | Audit producer | Audit sink |

This table governs [service-gate](local-service-access.md) requests only.
A priority is a scheduling hint on direct transport APIs. For example,
an urgent OTLP observation may still have a telemetry key. A trace ID or
claimed role is not proof of origin.

### EG-03 and EG-04. Local retention and offload

A scrubbed record with `time.time_trusted=false` and no exposed UTC can
be staged in the runtime. It must not pass the remote plaintext check, the
forwarding handler, native offload or the HTTP exporter. Trust belongs
to the original observation. A compressed batch is eligible only if all
its records are eligible. Do not relabel a local observation to retry it.

When the host clock fails either admission check, `process_host_span`
returns a `LocalOnly` audit for the observation. This includes the case
where a previously valid measurement expires before envelope validation
finishes. Pass the outcome to the sink for local persistence and check the
write result. A caller can also assemble an export outcome from public
types. Before a send, the sink rechecks eligibility. For the custom
gateway, it additionally checks that the compressed data came from the
same flush as the retained events. Keep the original `GuardedBatch` or a
clone. Rebuilding it from identical observations creates a separate flush.
The persistent HTTP journal still blocks a second attempt on those same
ordered observations.

Each flush creates a private, shared marker. The immutable batch, its
clones and its compressed frames share the marker until the last of them
is dropped. The sink compares marker identity through
`CompressedBatch::matches_batch`. Value equality alone cannot distinguish
repeated observations. A single atomic claim on the marker covers HTTP and
native compressed submissions, including clones. It contains no plaintext and never enters
the wire format or spool. This check is local to the process and does not
authenticate an event or a peer.

An attempt to send a record without time trust preserves the checked
events as `local-only` and returns a rejection. Mismatched gateway pairs
and missing or non-object spans in the JSON path are saved as `not-sent`.
No connection is made in either case. The stored data comes from the
checked events, never from an unrelated compressed payload.

### EG-05. Interpreting the response

The runtime requires a single JSON content type, HTTP 200, and a JSON object
within 64 KiB with unique member names. The custom gateway must return
the same trace receipt as the standard JSON endpoint.

| Response | Interpretation |
| --- | --- |
| No `partialSuccess` field, for example `{}` | All spans accepted by the HTTP endpoint. |
| `partialSuccess` with a nonempty warning and zero rejected spans | Accepted with a warning. A protobuf encoder may omit the default zero. |
| Positive rejected count, malformed receipt, unexpected status or transport error | No full acceptance. Persist the checked events as `delivery-unknown`. |

The count can be a JSON integer or a decimal string. The runtime rejects
snake-case spellings of known receipt fields and ignores other extension
fields. The exporter never
includes server-supplied text in spool records or denial reasons. An I/O
failure during fallback returns a spool error. A batch either fits in
one bounded transaction or is refused as a whole. Consult the
[reconciliation procedure](software-boundaries.md#reconcile-delivery) and the
[OTLP/HTTP response specification](https://opentelemetry.io/docs/specs/otlp/#otlphttp-response)
for full acceptance, warnings, partial acceptance and retry semantics.

### EG-06. Bound commit receipts

Use [`new_committing_otlp`](time-retention.md#verify-a-commit-receipt) for
an mTLS peer that implements the Velox extension. A plain `{}` cannot
confirm a request in this mode. Upstream HTTP acceptance remains distinct
from finding the same batch in a restored archive. An unknown delivery
stays unresolved even when its stored bytes match.

## Verification

Run these checks after fetching the locked dependencies:

```sh
cargo test --locked --offline -p velox-contracts -p velox-egress-guard -p velox-bridge -p velox-metrics-exporter -p velox-zenoh-sys
```

The default build exercises local memory, loopback UDP and loopback HTTP.
Run the [native loopback suite](validation.md#native-zenoh-pico) separately
to exercise the C boundary. Tests use synthetic inputs only.
