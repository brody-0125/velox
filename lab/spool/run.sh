#!/bin/bash
set -euo pipefail
export CARGO_INCREMENTAL=0
e=crates/observability/velox-metrics-exporter
s=crates/delivery/velox-spool
for version in base p0 p1; do
  echo "BUILD $version"
  git restore --source=a7e681300fb269beb274870167248b3ddb9ae901 --worktree -- "$e" "$s"
  if [[ $version != base ]]; then git restore --source=HEAD --worktree -- "$e"; fi
  if [[ $version == p1 ]]; then git restore --source=HEAD --worktree -- "$s"; fi
  cargo fmt -p velox-spool -p velox-metrics-exporter
  sha256sum "$e"/src/http_sink.rs "$s"/src/{lib,delivery,write_budget}.rs
  cargo clean --release -p velox-metrics-exporter -p velox-spool
  cargo test -q --release --locked -p velox-metrics-exporter -p velox-spool -- --nocapture
  bin=$(cargo test --release --locked -p velox-spool --test delivery --no-run --message-format=json | python3 -c 'import sys,json;print(next(i["executable"] for l in sys.stdin if (i:=json.loads(l)).get("executable")))')
  root=$(mktemp -d)
  sudo unshare --mount --propagation private -- bash -euc '
    mount -t tmpfs -o size=64k,nodev,noexec,nosuid,mode=0700 tmpfs "$1"
    export VELOX_ENOSPC_ROOT="$1"
    "$2" --ignored --exact private_tmpfs_enospc --nocapture
  ' _ "$root" "$bin"
  rmdir "$root"
  sed -i 's/tokio.workspace = true/tokio = { workspace = true, features = ["sync"] }/' "$e"/Cargo.toml
  # Configure only the harness. No replacement of the code under test.
  if [[ $version == base ]]; then
    sed -e 's/cfg(not(writer))/cfg(all())/g' -e 's/cfg(writer)/cfg(any())/g' lab/spool/load.rs > "$e"/examples/spool_load.rs
  else
    sed -e 's/cfg(not(writer))/cfg(any())/g' -e 's/cfg(writer)/cfg(all())/g' lab/spool/load.rs > "$e"/examples/spool_load.rs
  fi
  cargo build -q --locked --release -p velox-metrics-exporter --example spool_load
  cp target/release/examples/spool_load "bench-$version"
  rm "$e"/examples/spool_load.rs
done
python3 lab/spool/run.py | tee results.txt
