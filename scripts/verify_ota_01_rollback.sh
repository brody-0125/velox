#!/usr/bin/env bash
# Actual local audit-ledger tests only; no boot slot or install operation.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
cargo test --locked --offline -p velox-ota-audit replay_and_counter_survive_reopen_and_stale_temp
cargo test --locked --offline -p velox-ota-audit cooperating_writers_cannot_record_same_nonce_twice
