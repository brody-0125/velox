#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=${1:?pass the pinned Velox measurement checkout}
out=${2:?pass a new output path}
sha=ff299e45605dbe08153217abd6a33eb042ef3112
test "$(git -C "$repo" rev-parse HEAD)" = "$sha"
test ! -e "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git -C "$repo" archive "$sha" | tar -x -C "$work"
src="$work/crates/runtime/velox-runtime/src/measurement"
cp "$here/pipe.rs" "$src/embedded_pipe.rs"
# Only the disposable test build gains a private test module.
printf '\n#[cfg(test)]\nmod embedded_pipe { include!("embedded_pipe.rs"); }\n' >> "$src/replay.rs"
(cd "$work" && cargo test --locked --no-run --lib -p velox-runtime --message-format=json-render-diagnostics) > "$work/build.jsonl"
python3 - "$work/build.jsonl" "$out" <<'PY'
import json, shutil, sys
with open(sys.argv[1]) as stream:
    [binary] = [r["executable"] for r in map(json.loads, stream)
                if r.get("executable") and r["target"]["name"] == "velox_runtime"]
shutil.copy2(binary, sys.argv[2])
PY
