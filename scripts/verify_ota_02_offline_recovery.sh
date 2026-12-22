#!/usr/bin/env bash
# Actual synthetic retiring/revoked/time and skipped-counter tests, not a vehicle recovery.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
cargo test --locked --offline -p velox-ota-audit retiring_revoked_wrong_role_and_unknown_time
cargo test --locked --offline -p velox-ota-audit replay_and_counter_survive_reopen_and_stale_temp
