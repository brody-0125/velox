#!/usr/bin/env bash
# Local finite offline replay, with each consumer reading a sealed snapshot.
set -euo pipefail
umask 077
if [[ $# != 1 ]]; then
  echo "usage: $0 NEW_OUTPUT_DIRECTORY" >&2
  exit 2
fi
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
mkdir "$1"
out="$(cd "$1" && pwd)"
cd "$root"
cargo build --locked --offline --bins -p velox-runtime -p velox-vss-adapter
cargo run --locked --offline -p velox-runtime --example build_replay_wasm -- examples/sentinel_observation_score.wat "$out/score.wasm"
target="$(cargo metadata --locked --offline --no-deps --format-version 1 | python3 -c 'import json,sys;print(json.load(sys.stdin)["target_directory"])')/debug"
nonce="$(python3 -c 'import secrets; print(secrets.randbelow(2**64-1)+1)')"
# Hand an immutable descriptor to each observer with a private cursor.
"$target/velox_runtime" sealed canonical_model/signals.yaml \
  adapters/vss/canonical_to_vss.yaml examples/replay.jsonl "$nonce" "$out" \
  wasm "$out/score.wasm"
printf 'Replay results: %s\n' "$out"
