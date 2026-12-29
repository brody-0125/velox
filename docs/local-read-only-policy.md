# Offline read-only policy manifests

English / [한국어](local-read-only-policy.ko.md)

`velox_ota_audit::local_policy` verifies and records signed policy metadata for a
local runtime. It does not install software, operate a vehicle, load a production
trust store, or change the runtime. The only policy value is the audit-view
label, `summary` or `detailed`; the library never acts on that label.

## Verify and update a policy

1. Initialize a store once in an owner-controlled directory with the expected
   audience. Use `Store::open` thereafter. Opening a missing or malformed state
   file fails without resetting the saved revision.
2. Sign the typed manifest bytes returned by `local_policy::signed_bytes`.
   The Ed25519 signing domain is `velox:offline-read-only-policy:v1` followed by
   a zero byte. The schema binds the scope, audience, key ID, revision, validity
   period, and audit-view label. This representation is versioned for the runtime;
   it is not a general-purpose canonical JSON format.
3. Pass `Store::apply` the manifest, signature, independently supplied
   `TrustKey`, and a trusted UTC interval. Both ends of that closed interval must
   lie inside the manifest and key validity windows. Each window includes its
   start and excludes its end. Missing or inverted time, or uncertainty crossing
   either boundary, rejects the candidate.
4. Use `Store::current` with the current key status and trusted UTC interval
   to read the stored policy. A stored manifest can expire or lose trust after
   acceptance. Reopening the store alone does not revalidate its signature or
   authorize its use.

The verifier requires the `LocalPolicy` key role and the expected
`LocalReadOnly` scope and audience. An active key can authorize a strictly
newer revision; a retiring key can only validate an existing record. A revoked
key can do neither. Key status comes from the caller, not from signed policy
metadata. Switching keys does not reset the revision.

## Reopen and failure behavior

The persisted signed manifest and its revision occupy one file. A separate file
lock serializes cooperating callers. Validation failures and write failures
before rename leave the previous record in place. If directory sync fails
after rename, `DurabilityUnknown` means the new record may already be visible.
Reopen and inspect the stored revision before deciding whether to retry. The
store rejects equal revisions as replays and lower revisions as rollbacks.

This local file is not a tamper-resistant counter. The directory owner must
prevent unauthorized writes and must not restore old backups or reinitialize
deleted state. The library does not acquire trusted time, retrieve revoked
keys, or provide a production key lifecycle.

## Reproduce the local checks

From the workspace root, run the deterministic synthetic fixtures with the
pinned Rust toolchain:

```sh
cargo test --locked -p velox-ota-audit local_policy::
```

The fixtures exercise revision persistence and concurrent replay, key-state
transitions, invalid signatures and contexts, clock uncertainty, and retention
after a pre-rename error. All signing keys are test-only. External verification
remains HOLD; these checks do not qualify real hardware, deployment, or safety
behavior.
