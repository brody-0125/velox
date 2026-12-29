# Dry-run target and rollback compatibility

English / [한국어](dry-run-compatibility.ko.md)

Use `velox_ota_audit::compatibility_report::dry_run` to check two proposed
version snapshots in the local runtime. A successful report identifies the exact
artifact references checked and still sets `external_verification` to `HOLD`.
Neither the inputs nor the output authorize deployment.

## What the library checks

Supply the expected environment ID, target and rollback references, signed metadata for
each reference, a trusted compatibility-evidence key, and a trusted UTC
interval. Each snapshot must include one runtime, one diagnostic contract, and
one signal schema. The runtime constrains the diagnostic contract and signal
schema. The diagnostic contract also constrains the signal schema. Each
constraint is a signed inclusive version range. Missing, duplicate, or
unexpected components and dependency edges reject the snapshot.

The library checks that the signed environment ID, component, version, and SHA-256
claim match the request. Ed25519 signs the typed schema under the dedicated
`velox:synthetic-compatibility-evidence:v1` domain followed by a zero byte. The
caller supplies a key in the `CompatibilityEvidence` role. Active and retiring
keys may verify this inert evidence; revoked keys may not. The whole trusted
UTC interval must fit both validity windows, with inclusive starts and
exclusive ends.

The rollback snapshot cannot upgrade any component or substitute a different
digest at the same version. At least one component must move to a lower
version. Both snapshots must independently satisfy all constraints. On failure
the library reports the affected side, the component if applicable, and the
first reason found. It never emits a successful report for one side alone.

## Reproduce the checks

Run the deterministic fixtures from the workspace root:

```sh
cargo test --locked -p velox-ota-audit compatibility_report::
```

The fixtures use test-only keys and digest claims for synthetic metadata.
They cover complete and partial rollback, invalid combinations, missing or
duplicate graph members, key role and status, time uncertainty, and signed
metadata tampering.

## Limits

The report verifies signed metadata and compatibility within a fixed synthetic
profile. It does not read artifact bytes to check their digests, establish the
current system state, simulate a transition, or prove real ECU combinations.
It does not provide a Hardware Security Module (HSM), provision keys, install
artifacts, or perform vehicle OTA. Those external gates remain on hold.
