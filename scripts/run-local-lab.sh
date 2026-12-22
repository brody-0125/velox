#!/usr/bin/env bash
# Local finite offline replay, with each consumer using its own leased slot.
set -euo pipefail
if [[ $# != 1 ]]; then
  echo "usage: $0 NEW_OUTPUT_DIRECTORY" >&2
  exit 2
fi
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
mkdir "$1"
out="$(cd "$1" && pwd)"
cd "$root"
cargo build --locked --offline --bins -p velox-runtime -p velox-vss-adapter
cargo run --locked --offline -p velox-runtime --example build_lab_wasm -- examples/sentinel_observation_score.wat "$out/score.wasm"
target="$(cargo metadata --locked --offline --no-deps --format-version 1 | python3 -c 'import json,sys;print(json.load(sys.stdin)["target_directory"])')/debug"
shm="/velox-lab-$$-$RANDOM"
nonce="$(python3 -c 'import secrets; print(secrets.randbelow(2**64-1)+1)')"
created=0
cleanup() {
  if [[ "$created" == 1 ]]; then
    "$target/velox_runtime" cleanup "$shm" || echo "Manual cleanup required for $shm" >&2
  fi
}
trap cleanup EXIT
# Source demo TTL is intentionally unchanged; a slow lab host can produce STALE observations.
"$target/rt_collector" "$shm" 8 canonical_model/signals.yaml examples/replay.jsonl "$nonce" > "$out/collector.json"
created=1
common=("$shm" canonical_model/signals.yaml 4 5000 "$out/spool" "$out/fallback")
"$target/signal_sentinel" "${common[@]}" wasm "$out/score.wasm" > "$out/sentinel.jsonl"
"$target/spool_writer" "${common[@]}" > "$out/spool.jsonl"
"$target/metrics_exporter" "${common[@]}" > "$out/metrics.json"
"$target/local_diag_cli" "${common[@]}" > "$out/diag.jsonl"
"$target/vss_adapter" "$shm" canonical_model/signals.yaml adapters/vss/canonical_to_vss.yaml 4 5000 > "$out/vss.jsonl"
"$target/velox_runtime" cleanup "$shm"
created=0
printf 'Lab results: %s\n' "$out"
