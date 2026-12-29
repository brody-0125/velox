# Verify local audit segments

English / [한국어](local-audit-segments.ko.md)

Use the local audit utility to seal synthetic events and verify them against an
expected head digest saved separately. It does not read the runtime security
spool automatically or authorize deployment. Do not feed it production logs.

## Seal and verify a synthetic segment

From the repository root, run these commands on Linux with Python 3.11 or
later. The example creates an isolated segment and captures its expected head
at creation time.

```sh
work=$(mktemp -d)
printf '%s\n' '{"event":"egress_denied","outcome":"blocked","detail":"synthetic"}' \
  > "$work/observations.jsonl"
python3 scripts/local_audit_segment.py seal \
  "$work/observations.jsonl" "$work/audit.jsonl" > "$work/receipt.json"
head=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["head"])' \
  "$work/receipt.json")
python3 scripts/local_audit_segment.py verify "$work/audit.jsonl" \
  --expected-head "$head" --root .
```

Verification reports `integrity: verified` and `metadata: matched` when the
segment matches the expected head and the same four local files are present
and unchanged. Keep the expected head outside the segment and protect it
independently. The scratch receipt in this example is for demonstration, not
a protected external anchor.

## Input and stored data

The input has one JSON object per line, terminated by LF. The utility keeps
only enumerated `event` and `outcome` values. The event can be
`egress_denied`, `wasm_quarantine_observed`, `artifact_rejected`, or
`unknown`. The outcome can be `blocked`, `observed`, or `unknown`.
Omitted fields become `unknown`; unrecognized values fail validation.
All other fields are discarded. Stored rows add a sequence and previous
digest, not raw messages, identities, timestamps, credentials, or values
from the original payload.

The parser accepts at most 1,024 events, 4,096 bytes per line including LF,
and 16 JSON levels including scalar values. It rejects duplicate keys and
non-finite numbers. It opens a new destination with owner-only permissions
and refuses to overwrite it. An interrupted write may leave an incomplete
segment; the verifier requires a valid terminal seal.

The header captures SHA-256 digests for `Cargo.lock`, `rust-toolchain.toml`,
`Dockerfile`, and `deploy/systemd/velox-runtime.service`, up to 1 MiB each.
Missing files are recorded as unknown. Use `verify --root` to compare the
current files with that snapshot, or omit it to check segment integrity only.

## Interpret the result

| Exit code | Meaning |
| --- | --- |
| 0 | Segment matches the expected head. If requested, metadata also matches and is complete. |
| 1 | Segment is incomplete, or a requested metadata comparison found missing evidence or drift. |
| 2 | Input, seal, or expected head is invalid, or the utility could not read the requested files. |

The `seal` command returns a creation receipt, not a verification verdict.
Both commands report `HOLD`, IDS `NOT_ASSESSED`, and deployment scan
`NOT_RUN`. A digest identifies bytes, not the identity or authority of
the producer. This tool does not authenticate events, replace protected
storage, scan an image, prove deployed dependencies match the lockfile, or
detect attacks. It records one finite segment and does not claim continuity
across segments or process restarts.
