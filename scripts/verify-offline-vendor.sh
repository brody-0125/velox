#!/usr/bin/env bash
# Build from a fresh Cargo home and a local vendored source tree.
set -euo pipefail
if [[ $# -lt 1 || $# -gt 2 || ( $# -eq 2 && "$2" != "--archive" ) ]]; then echo "usage: $0 NEW_VENDOR_DIRECTORY [--archive]" >&2; exit 2; fi
archive="${2:-}"
mkdir "$1"
out="$(cd "$1" && pwd)"
cd "$(dirname "${BASH_SOURCE[0]}")/.."
sha256sum Cargo.lock > "$out/lock.before.sha256"
cargo vendor --locked --offline --versioned-dirs "$out/vendor" > "$out/config.toml"
mkdir "$out/empty-cargo-home"
export CARGO_HOME="$out/empty-cargo-home"
export CARGO_TARGET_DIR="$out/target"
cargo test --config "$out/config.toml" --locked --offline --workspace 2>&1 | tee "$out/vendor-test.txt"
sha256sum -c "$out/lock.before.sha256"

(cd "$out" && find vendor -type f -print0 | sort -z | xargs -0 sha256sum > vendor-files.sha256)
(cd "$out" && sha256sum vendor-files.sha256 > vendor-files.sha256.sha256)
if [[ "$archive" == "--archive" ]]; then
  # This generated configuration is path-specific; pass its replacement
  # directory explicitly if the archive is moved.
  cp Cargo.lock "$out/Cargo.lock"
  (cd "$out" && tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -czf vendor-source.tar.gz vendor config.toml Cargo.lock vendor-files.sha256)
  (cd "$out" && sha256sum vendor-source.tar.gz > vendor-source.tar.gz.sha256)
fi
