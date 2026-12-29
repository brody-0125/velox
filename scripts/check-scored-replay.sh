#!/usr/bin/env bash
# Run against separate read-only checkouts until the receiver and fixtures land.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
quality=${1:?measurement checkout}
embedded=${2:?embedded checkout}
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
git -C "$quality" archive HEAD | tar -C "$work" -xf -
pkg=crates/runtime/velox-runtime
dest="$work/$pkg/examples/scored_schedule"
mkdir -p "$dest"
cp "$here/tests/replay/scored_schedule.rs" "$dest/main.rs"
cp "$here/$pkg/src/replay_rule.rs" "$here/$pkg/examples/scored_replay/session.rs" "$dest/"
export CARGO_TARGET_DIR="$work/target"
(cd "$work" && cargo build --locked -p velox-runtime --example scored_schedule)
(cd "$work" && cargo test --locked --offline -p velox-runtime --example scored_schedule)
python3 "$here/scripts/check_scored_schedule.py" "$work/target/debug/examples/scored_schedule" \
    "$work/canonical_model/signals.yaml" "$embedded/tests/embedded"
