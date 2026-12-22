#!/usr/bin/env bash
set -euo pipefail
if [[ $# != 1 ]]; then echo "usage: $0 NEW_REPORT_DIRECTORY" >&2; exit 2; fi
mkdir "$1"
out="$(cd "$1" && pwd)"
cd "$(dirname "${BASH_SOURCE[0]}")/.."
cargo bench --locked --offline -p velox-shm-ipc --bench ring_hot_path 2>&1 | tee "$out/ring-hot-path.txt"
cargo run --locked --offline -p velox-bridge --example train_local_dictionary -- "$out/dictionary" 2>&1 | tee "$out/dictionary.txt"
