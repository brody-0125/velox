#!/usr/bin/env bash
set -euo pipefail
if [[ $# != 1 ]]; then echo "usage: $0 NEW_OUTPUT_DIRECTORY" >&2; exit 2; fi
out="$(realpath -m "$1")"
cd "$(dirname "${BASH_SOURCE[0]}")/.."
cargo run --locked --offline -p velox-bridge --example train_local_dictionary -- "$out"
