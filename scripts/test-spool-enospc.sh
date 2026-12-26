#!/usr/bin/env bash
# Linux only. The caller must have permission to create a private mount namespace.
set -euo pipefail
root="$(mktemp -d)"
trap 'rmdir "$root"' EXIT
bin="$(cargo test --locked --offline -p velox-spool --test delivery --no-run --message-format=json |
    python3 -c 'import json,sys
[exe] = [item["executable"] for line in sys.stdin if (item:=json.loads(line)).get("executable")]
print(exe)')"
unshare --mount --propagation private -- bash -euc '
    mount -t tmpfs -o size=64k,nodev,noexec,nosuid,mode=0700 tmpfs "$1"
    export VELOX_ENOSPC_ROOT="$1"
    "$2" --ignored --exact private_tmpfs_enospc --nocapture
' _ "$root" "$bin"
