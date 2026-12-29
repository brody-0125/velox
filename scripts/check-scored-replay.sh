#!/usr/bin/env bash
# Run against separate read-only checkouts until the receiver and fixtures land.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
quality=${1:?measurement checkout}
embedded=${2:?embedded checkout}
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
git -C "$quality" archive HEAD | tar -C "$work" -xf -
for name in restart withdrawal; do
    cmp "$work/tests/embedded/$name.jsonl" "$embedded/tests/embedded/$name.jsonl"
done
pkg=crates/runtime/velox-runtime
dest="$work/$pkg/examples/scored_schedule"
mkdir -p "$dest"
cp "$here/tests/replay/scored_schedule.rs" "$dest/main.rs"
cp "$here/$pkg/src/replay_rule.rs" "$here/$pkg/examples/scored_replay/session.rs" "$dest/"
export CARGO_TARGET_DIR="$work/target"
(cd "$work" && cargo build --locked -p velox-runtime --example scored_schedule)
(cd "$work" && cargo test --locked --offline -p velox-runtime --example scored_schedule)
(cd "$work" && cargo test --locked --offline -p velox-runtime --lib)
python3 "$here/scripts/check_scored_schedule.py" "$work/target/debug/examples/scored_schedule" \
    "$work/canonical_model/signals.yaml" "$embedded/tests/embedded"
binary="$work/target/debug/examples/scored_schedule"
python3 "$here/tests/replay/quality_scenarios.py" "$binary" "$work/tests/embedded/test_measurement_replay.py"
if [[ $# == 4 ]]; then
    python3 "$here/scripts/scored_replay_evidence.py" capture "$binary" \
        "$work/canonical_model/signals.yaml" "$3" "$4"
elif [[ $# != 2 ]]; then
    echo "expected QUALITY EMBEDDED [SCHEDULE NEW_OUTPUT]" >&2
    exit 2
fi
