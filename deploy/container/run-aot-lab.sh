#!/usr/bin/env bash
# Installed local lab entrypoint: one process namespace, independent consumers.
set -euo pipefail
if [[ $# != 1 ]]; then echo "usage: velox-lab NEW_OUTPUT_DIRECTORY" >&2; exit 2; fi
mkdir "$1"
out="$(cd "$1" && pwd)"
root=/opt/velox
shm="/velox-lab-$$-$RANDOM"
# Local synthetic run identifier, not a vehicle identity.
nonce="$(date +%s)$$"
created=0
cleanup() {
    if [[ "$created" == 1 ]]; then
        /usr/local/bin/velox_runtime cleanup "$shm" || echo "Manual cleanup required for $shm" >&2
    fi
}
trap cleanup EXIT
rt_collector "$shm" 8 "$root/canonical_model/signals.yaml" "$root/examples/replay.jsonl" "$nonce" > "$out/collector.json"
created=1
common=("$shm" "$root/canonical_model/signals.yaml" 4 5000 "$out/spool" "$out/fallback")
signal_sentinel "${common[@]}" aot "$root/fixture/test-only.cwasm" "$root/fixture/test-only.manifest.json" "$root/fixture/test-only.sig" "$root/fixture/test-only.pub" > "$out/sentinel.jsonl"
spool_writer "${common[@]}" > "$out/spool.jsonl"
metrics_exporter "${common[@]}" > "$out/metrics.json"
local_diag_cli "${common[@]}" > "$out/diag.jsonl"
vss_adapter "$shm" "$root/canonical_model/signals.yaml" "$root/adapters/vss/canonical_to_vss.yaml" 4 5000 > "$out/vss.jsonl"
velox_runtime cleanup "$shm"
created=0
