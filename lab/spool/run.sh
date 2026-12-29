#!/bin/bash
set -euo pipefail
export CARGO_INCREMENTAL=0
e=crates/observability/velox-metrics-exporter
s=crates/delivery/velox-spool
top="$PWD"
work=$(mktemp -d)
cleanup() {
  for name in base p0 p1; do
    if [[ -f "$work/$name/.git" ]]; then
      git -C "$top" worktree remove --force "$work/$name"
    fi
  done
  rm -rf -- "$work"
}
trap cleanup EXIT
export CARGO_TARGET_DIR="$work/target"
for version in base p0 p1; do
  echo "BUILD $version"
  case "$version" in
    base) sha=d48da412a62503def8d9273f0df127d201549fde ;;
    p0) sha=46148ff3c0df835cc51f03aa3b75c6823786c9e5 ;;
    p1) sha=976ed67524cd2b3b1f2feabc975a8f7d185565a6 ;;
  esac
  git worktree add --detach "$work/$version" "$sha"
  cd "$work/$version"
  test "$(git rev-parse HEAD)" = "$sha"
  cargo fmt --check -p velox-spool -p velox-metrics-exporter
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
  # Instrument the real queue and sink only after testing the unmodified revision.
  python3 "$top/lab/spool/instrument.py" "$version"
  if [[ $version == base ]]; then
    sed -e 's/cfg(not(writer))/cfg(all())/g' -e 's/cfg(writer)/cfg(any())/g' "$top/lab/spool/load.rs" > "$e"/examples/spool_load.rs
  else
    sed -e 's/cfg(not(writer))/cfg(any())/g' -e 's/cfg(writer)/cfg(all())/g' "$top/lab/spool/load.rs" > "$e"/examples/spool_load.rs
  fi
  cargo build -q --locked --release -p velox-metrics-exporter --example spool_load
  cp "$CARGO_TARGET_DIR/release/examples/spool_load" "$work/bench-$version"
  cd "$top"
done
python3 lab/spool/run.py "$work" | tee results.txt
