# Package and verify local evidence

English / [한국어](evidence-bundles.ko.md)

Use a version 2 evidence bundle to link offline artifacts to checks, requirements,
and review gates. A successful integrity check leaves the bundle at `HOLD`.
Reviewers must assess the underlying evidence separately.

## Create a version 2 bundle

Run this example from the repository root with Python 3.11 or later. The example
uses synthetic input and does not claim a successful hardware check.

```sh
work=$(mktemp -d)
printf 'synthetic replay observation\n' > "$work/replay.txt"
cat > "$work/evidence.json" <<'JSON'
{
  "checks": [
    {
      "id": "replay-check",
      "requirements": ["replay-integrity"],
      "gates": ["local-review"],
      "files": ["replay.txt"],
      "status": "recorded",
      "reason": null
    },
    {
      "id": "target-check",
      "requirements": ["target-behavior"],
      "gates": ["target-review"],
      "files": [],
      "status": "unknown",
      "reason": "Target hardware was not available"
    }
  ],
  "build": {
    "source_revision": null,
    "toolchain": null,
    "dependency_inventory": null
  },
  "retention": {"policy_reference": null, "retain_until": null},
  "correction": null
}
JSON
python3 scripts/package_audit_bundle.py --out "$work/evidence.tgz" \
  --metadata "$work/evidence.json" "$work/replay.txt"
python3 scripts/package_audit_bundle.py --verify "$work/evidence.tgz"
```

The verifier prints `integrity: verified`, `review_status: HOLD`, the schema
version, and the generation ID in JSON. It exits with status 2 if the bundle
is invalid. To check against an ID you obtained independently, pass it as
`--expected-generation`.

## Read or change metadata

| Field | How to fill it |
| --- | --- |
| `checks` | Use unique check IDs. Each check lists at least one requirement and one gate. Use the archived basenames in `files`. A recorded check requires at least one file and a null reason. An unknown check requires a reason and can include partial evidence. Recorded means available for inspection, not passed. |
| `build` | Record the source revision and toolchain as strings when known. If available, include a dependency inventory file and use its basename in `dependency_inventory`. Use null for values you cannot support. A lockfile inventory is not a signed software bill of materials (SBOM). |
| `retention` | Supply both a known policy reference and a `YYYY-MM-DD` retention date, or set both to null. The script checks the date format, not who set the policy or whether it applies. |
| `correction` | Set to null for the first generation. For a correction, provide the previous generation ID in `supersedes` and a nonempty `reason`. Pass the previous version 2 archive as `--previous` when packaging and verifying the correction. |

The manifest stores the check records and a reverse index from each referenced
requirement, gate, or check file to its check IDs. Every payload file must be
linked to a check or be the dependency inventory. The verifier rejects duplicate
IDs and links, references to absent files, and mismatches in the index. The
script does not confirm whether the caller's requirement or gate IDs belong to
an external catalog.

The generation ID is the SHA-256 digest of the canonical manifest without the
ID field. The digest covers metadata, trace links, and payload digests. Input
ordering does not affect the ID or archive bytes for a fixed toolchain.
Packaging refuses to overwrite an existing archive. Corrections produce new
archives and verify only the supplied immediate predecessor, not the full
lineage. Keep older archives separately if you need to review the full history.

## Compatibility and limits

Omit `--metadata` to write the original version 1 manifest. The verifier still
checks its payload hashes, but version 1 has no generation ID or trace index.
Archive limits are 512 payload files, 64 MiB per file, 128 MiB of payload, and
a 1 MiB manifest. The verifier reads without extracting files.

A valid hash shows that the contents match the manifest. It does not verify
who produced the archive or prevent someone from replacing both the contents
and the manifest. Keep the expected generation ID outside the archive if you
need to compare it with a trusted reference. The tool does not sign evidence,
decide vulnerabilities, enforce retention, qualify hardware, or authorize
deployment.
