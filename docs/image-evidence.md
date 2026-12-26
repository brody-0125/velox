# Signed offline image evidence

The `offline-image` job builds one Linux amd64 image from the exact Git event
revision. Its artifact contains an SPDX 2.3 inventory, a compiler report, a
validated offline replay result, a signed statement, the temporary signer's
public key and a verification summary. No registry upload or installation
occurs. Release stays on **HOLD** even when every software check passes.

## Reproduce one image

Run from a clean checkout with Docker BuildKit, Git, Python 3.11+ and OpenSSL 3.
Use a new output directory. The pinned base images and locked dependencies
need an initial download. Compilation and execution run without a network.

```bash
set -euo pipefail
revision=$(git rev-parse HEAD)
git -c core.autocrlf=false archive --format=tar "$revision" |
  docker build --platform linux/amd64 --build-arg VELOX_REVISION="$revision" \
    -t "velox-lab:$revision" -
python3 scripts/image_evidence.py capture --image "velox-lab:$revision" \
  --revision "$revision" --directory ./image-evidence
```

The capture command inspects a local image, verifies the revision, user,
launch command, selected files and program hashes, then starts that inspected
image with all capabilities dropped and networking disabled. It removes only
its own temporary container. Run it only for your trusted lab build.

The build records [Cargo compiler artifacts](https://doc.rust-lang.org/cargo/reference/external-tools.html#json-messages)
and intersects them with the normal [target dependency tree](https://doc.rust-lang.org/cargo/commands/cargo-tree.html).
Only the runtime with its AOT feature and the VSS adapter supply binaries.
An inconsistent graph, JIT compiler, missing artifact, mismatched lock
checksum or unexpected executable blocks collection.

| Evidence | What to check |
| --- | --- |
| `lab-build.json` | Hashes of the build inputs and lockfile, compiler, target, feature sets, normal dependency edges and seven binary digests |
| `velox.spdx.json` | [SPDX 2.3](https://spdx.github.io/spdx-spec/v2.3/) packages for the selected Rust graph and installed Debian packages, plus hashes of executable and replay inputs |
| `replay.json` | Four synthetic observations, sealed snapshot and five independent readers |
| `statement.json` | Docker image ID, event revision, digests of these three files, dpkg database digest, inventory counts and HOLD verdict |
| `statement.sig` and `lab-public.pem` | Detached Ed25519 signature over the exact statement bytes and the public verification key |

The Docker image ID can identify an OCI index or image configuration,
depending on the engine. A rebuild can produce a different ID. The report
describes the inspected image. It excludes build tools, proc macros,
unpackaged system files and a link-time code-retention analysis. Third-party
licenses, Rust advisories and the lockfile inventory are separate reviews.

## Verify the artifact independently

Obtain the expected image ID, Git revision and public-key fingerprint from
a separately trusted record of the CI run. The fingerprint is SHA-256 of the
DER-encoded public key. Pin those values without the `sha256:` prefix.
An embedded public key alone cannot authenticate the build service.

```bash
python3 scripts/image_evidence.py verify --directory ./image-evidence \
  --revision "$revision" --image-sha256 "$image" --expected-key-sha256 "$issuer"
```

The capture process deletes the temporary private key after signing.
This lab signature provides integrity relative to the recorded key.
A production signer must use an independently provisioned trust anchor.

## Independent review records

An operator can check two detached, externally signed records without
granting deployment rights. Both public-key pins must be independently
provisioned and distinct from one another and the evidence signer. In the
review directory, each role supplies `ROLE.json`, `ROLE.sig` and `ROLE.pem`
with `ROLE` equal to `independent-reviewer` or `release-authority`.

The exact signed JSON object contains only `role`, `scope` set to
`offline_lab`, `statement_sha256`, `decision` set to `accept` or `hold`,
`issued_on` and `expires_on`. Dates use `YYYY-MM-DD` with an exclusive
expiry. Use sorted keys, compact separators, ASCII JSON and one final LF.
A signed authority decision cannot predate the independent review.

```bash
python3 scripts/review_image.py --directory ./image-evidence --records ./reviews \
  --revision "$revision" --image-sha256 "$image" --expected-key-sha256 "$issuer" \
  --as-of "$review_date" --independent-reviewer-sha256 "$reviewer" \
  --release-authority-sha256 "$authority"
```

Omitted pins or missing decisions keep offline review on HOLD. Invalid
signatures, expired decisions and repeated signing identities cause errors.
`RECORDS_COMPLETE` describes the offline review only. Hardware qualification,
independent human judgment and deployment control remain outside this tool.
