#!/usr/bin/env bash
# Installed local lab entrypoint: one process namespace, independent consumers.
set -euo pipefail
umask 077
if [[ $# != 1 ]]; then echo "usage: velox-lab NEW_OUTPUT_DIRECTORY" >&2; exit 2; fi
mkdir "$1"
out="$(cd "$1" && pwd)"
root=/opt/velox
nonce="$(date +%s)$$"
exec /usr/local/bin/velox_runtime sealed "$root/canonical_model/signals.yaml" \
    "$root/adapters/vss/canonical_to_vss.yaml" "$root/examples/replay.jsonl" "$nonce" "$out" \
    aot "$root/fixture/test-only.cwasm" "$root/fixture/test-only.manifest.json" \
    "$root/fixture/test-only.sig" "$root/fixture/test-only.pub"
