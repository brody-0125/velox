# Observation and artifact contracts

English / [한국어](contracts.ko.md)

## Canonical replay

The collector reads a JSON Lines file. Each object has the following fields:

| Field | Type | Meaning |
|---|---|---|
| `signal_id` | Unsigned 32-bit integer | Nonzero ID from the canonical registry |
| `value` | Number | Value in the canonical unit |
| `quality` | Integer | 0 = eligible, 1 = stale, 2 = invalid |

The [example replay](../examples/replay.jsonl) contains four synthetic records. The collector rejects unknown IDs and malformed quality codes before creating the shared-memory object. Out-of-range numbers become invalid with a neutral stored placeholder; consumers expose no valid numeric value for those samples.

The registry includes both a model version and a signal registry version. An ID-bearing registry must declare the version and contain unique nonzero IDs. The canonical validator rejects external projection and vehicle candidate keys. Build a normalized artifact and its checksum in a new directory:

```bash
cargo run --locked --offline -p velox-canonical-validate --bin canonical_validate -- canonical_model/signals.yaml ./canonical-output
(cd canonical-output && sha256sum -c canonical-model.sha256)
```

The [SDV observation capability profile](sdv-observation-profile.md) tracks
standard-derived candidates and existing runtime coverage separately from runtime IDs.

See the [typed observation contract](typed-observation-contract.md) for
separately versioned offline fixtures. The v1 collector does not consume them.

## Registry and projection YAML

Use one UTF-8 document per file, up to 1 MiB each. The canonical validator,
runtime catalog, VSS adapter and normalization example share the same
reader and parser. The runtime accepts explicit mappings and sequences up to
32 levels deep and 65,536 parser nodes. Duplicate mapping keys, anchors,
aliases, merge keys, non-finite floats and unsupported tags are rejected. Expand shared
values explicitly before using a file that relied on anchors or merges.

The file reader stops after at most one byte beyond the limit. In-memory
parsing applies the same size limit. Syntax errors report a location when
available, without copying source excerpts. Parsing and domain validation
are separate steps. Registry IDs, permitted mappings and read-only
direction still have to pass their existing checks.

Run `cargo test --locked --offline -p velox-canonical-validate -p velox-vss-adapter`
to check the input limits, registry and projection rules.

## VSS projection

The separate [overlay](../adapters/vss/canonical_to_vss.yaml) binds to the canonical signal registry and COVESA Vehicle Signal Specification (VSS) 4.2. Only the two declared read-only sensor mappings are available. `Vehicle.Speed` converts m/s to km/h. Steering wheel angle converts radians to rounded degrees within the VSS int16 range when its positive-left convention is explicit.

The adapter produces local JSON Lines, not Eclipse KUKSA gRPC messages. It has no actuator or reverse mapping path. See the pinned VSS [vehicle definitions](https://github.com/COVESA/vehicle_signal_specification/blob/v4.2/spec/Vehicle/Vehicle.vspec) and [chassis definitions](https://github.com/COVESA/vehicle_signal_specification/blob/v4.2/spec/Chassis/Chassis.vspec).

## Guarded event

Follow the [guarded egress policy](guarded-egress.md) for subject syntax and HTTP receipts. Staging requires a concrete telemetry or audit key, unique JSON member names, transport mode `listen_only`, explicit `privacy.scrubbed=true`, a time-trust flag and a SHA-256 field. The cross-rule validator checks digest syntax. The egress guard also recomputes the digest, rejects named private fields and excludes canonical-only subjects. Free text still requires upstream scrubbing.

Use `GuardedEvent::new` for local staging. A scrubbed observation without trusted time can be staged if it exposes no UTC in `time.ts_utc`. Both `check_egress_plaintext` and `evaluate_remote_egress` require `time.time_trusted=true` for remote use. A later session clock update cannot change this flag.

The native local-replay transport caps one plaintext payload at 1,024 bytes. Its compressed batch wire frame uses this layout:

| Offset | Size | Field |
|---|---:|---|
| 0 | 4 | ASCII magic `VZB1` |
| 4 | 4 | Dictionary ID, big-endian |
| 8 | 4 | Original byte length, big-endian |
| 12 | 64 | Dictionary SHA-256 as hexadecimal |
| 76 | Remaining | Compressed bytes |

The wire frame cap is 32,768 bytes. The configured native fragmented-message cap is 65,536 bytes. The receiver can use `decode_wire_batch` with its configured dictionary ID and output limit. The wire header does not authenticate the content.

## Offline release evidence

The audit crate authenticates a domain-separated typed manifest with Ed25519. It binds target, base version range, canonical version range, registry version range, Wasm ABI range, campaign, nonce, counter, expiry and both compressed and decompressed hashes. A dictionary, when declared, also has its actual embedded ID and digest checked before decompression.

Verification requires trusted UTC, an independently supplied release-evidence key and valid key status. Revoked keys always fail. Retiring keys work within their validity interval. The verifier does not authorize a release when the clock is untrusted.

The ledger records evidence under a cooperating-process lock and a sync/rename operation. It rejects reused campaign/nonces and counters that do not increase. It does not represent a hardware security module (HSM), a tamper-proof counter or a real installed vehicle state.
