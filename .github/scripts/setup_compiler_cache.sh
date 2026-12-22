#!/usr/bin/env bash
# Use a disposable compiler-cache store; only export a wrapper after setup succeeds.
set -euo pipefail

prepare() {
  local cache_home prefix mode
  cache_home="$RUNNER_TEMP/velox-compiler-cache"
  printf 'SCCACHE_DIR=%s\nCARGO_TARGET_DIR=%s\n' \
    "$cache_home" "$RUNNER_TEMP/velox-ci-target" >> "$GITHUB_ENV"

  mode=off
  case "${EVENT:-}:${GITHUB_REF:-}" in
    push:refs/heads/main) mode=seed ;;
    workflow_dispatch:refs/heads/main)
      if [[ "${NO_CACHE:-}" == false ]]; then mode=read; fi
      ;;
    pull_request:refs/pull/*/merge)
      if [[ "${BASE_REF:-}" == main ]]; then mode=read; fi
      ;;
  esac
  if [[ ! "${ImageOS:-}" =~ ^[a-zA-Z0-9._-]+$ ||
        ! "${ImageVersion:-}" =~ ^[a-zA-Z0-9._-]+$ ||
        "${RUNNER_OS:-}" != Linux || "${RUNNER_ARCH:-}" != X64 ||
        ! "${CONFIG_HASH:-}" =~ ^[0-9a-f]{64}$ ]]; then
    mode=off
  fi
  printf 'mode=%s\n' "$mode" >> "$GITHUB_OUTPUT"
  if [[ "$mode" == off ]]; then return; fi

  prefix="velox-rustc-main-v1-${RUNNER_OS}-${RUNNER_ARCH}-${ImageOS}-${ImageVersion}-${RUSTUP_TOOLCHAIN}-sccache-0.12.0-${CONFIG_HASH}-"
  if [[ "$EVENT" == pull_request ]]; then
    local key
    # An exact key selected in main's namespace prevents blind PR-prefix restores.
    # No selected key means no cache action; the ordinary compiler still runs.
    if key="$(timeout 15s python3 .github/scripts/select_main_compiler_cache.py "$prefix")" && [[ -n "$key" ]]; then
      printf 'key=%s\n' "$key" >> "$GITHUB_OUTPUT"
    fi
  else
    printf 'prefix=%s\nkey=%s%s-end\n' "$prefix" "$prefix" "$GITHUB_SHA" >> "$GITHUB_OUTPUT"
  fi
}

start() {
  local bundle install_dir wrapper
  bundle=sccache-v0.12.0-x86_64-unknown-linux-musl
  install_dir="$(mktemp -d "$RUNNER_TEMP/velox-sccache-bin.XXXXXXXX")"
  curl --fail --location --silent --show-error --retry 1 --retry-max-time 45 --max-time 35 \
    --output "$install_dir/$bundle.tar.gz" \
    "https://github.com/mozilla/sccache/releases/download/v0.12.0/$bundle.tar.gz"
  printf '%s  %s\n' b0e89ead6899224a4ba2b90e9073bf1ce036d95bab30f3dc33c1e1468bc4ad44 \
    "$install_dir/$bundle.tar.gz" | sha256sum --check --status
  tar -xzf "$install_dir/$bundle.tar.gz" -C "$install_dir" --strip-components=1 "$bundle/sccache"
  wrapper="$install_dir/sccache"
  test "$("$wrapper" --version)" = 'sccache 0.12.0'
  : > "$install_dir/config.toml"
  export SCCACHE_CONF="$install_dir/config.toml"
  export SCCACHE_SERVER_UDS="$install_dir/server.sock"
  export SCCACHE_CACHE_SIZE=768M
  timeout 20s "$wrapper" --start-server
  timeout 20s "$wrapper" --zero-stats
  printf 'RUSTC_WRAPPER=%s\nSCCACHE_CONF=%s\nSCCACHE_SERVER_UDS=%s\nSCCACHE_CACHE_SIZE=%s\nSCCACHE_IGNORE_SERVER_IO_ERROR=1\n' \
    "$wrapper" "$SCCACHE_CONF" "$SCCACHE_SERVER_UDS" "$SCCACHE_CACHE_SIZE" >> "$GITHUB_ENV"
}

summary() {
  local status
  if [[ "$CACHE_MODE" == off ]]; then
    status='disabled; direct compiler'
  elif [[ "$WRAPPER_READY" == success && -n "$MATCHED_KEY" ]]; then
    status='compatible archive restored; compiler performs per-input lookup'
  elif [[ "$WRAPPER_READY" == success ]]; then
    status='no archive; compiling and populating a local cache'
  elif [[ "$RESTORE_OUTCOME" == skipped ]]; then
    status='no eligible main archive; direct compiler'
  elif [[ "$RESTORE_OUTCOME" != success ]]; then
    status='restore unavailable; direct compiler'
  elif [[ "$CACHE_MODE" == read && -z "$MATCHED_KEY" ]]; then
    status='no compatible archive; direct compiler'
  else
    status='sccache setup unavailable; direct compiler'
  fi
  printf '\n### Rust compiler cache\n\n- Policy: %s\n' "$status" >> "$GITHUB_STEP_SUMMARY"
}

finish() {
  local bytes stats
  stats="$RUNNER_TEMP/velox-sccache-stats.json"
  timeout 20s "$RUSTC_WRAPPER" --show-stats --stats-format=json > "$stats"
  timeout 20s "$RUSTC_WRAPPER" --stop-server >/dev/null
  bytes="$(du -sb -- "$SCCACHE_DIR" | cut -f1)"
  printf -- '- Local compiler cache tree size: %s bytes\n' "$bytes" >> "$GITHUB_STEP_SUMMARY"
  if (( bytes <= 0 || bytes > 1073741824 )); then
    echo 'Local cache exceeds the 1 GiB pre-upload limit or is empty; not saving.' >&2
    return 1
  fi
  python3 .github/scripts/report_compiler_cache.py "$stats" >> "$GITHUB_STEP_SUMMARY"
}

case "${1:-}" in
  prepare) prepare ;;
  start) start ;;
  summary) summary ;;
  finish) finish ;;
  *) printf 'Usage: %s {prepare|start|summary|finish}\n' "$0" >&2; exit 2 ;;
esac
