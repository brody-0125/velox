# 0001 — Group packages by responsibility and preserve Cargo identities

English / [한국어](0001-workspace-groups.ko.md)

| Field | Value |
| --- | --- |
| Status | Accepted, recorded retrospectively |
| Decision and implementation | [PR #72](https://github.com/brody-0125/velox/pull/72), merged into [da71a57](https://github.com/brody-0125/velox/commit/da71a57da102f1a28f49189c5bc79f633795793a) |
| Scope | All 15 Cargo packages and repository-relative paths |
| Earlier state | [Flat workspace](https://github.com/brody-0125/velox/blob/9d66babb352fe310b7f0dfd6cf5a3a91834b2c9d/Cargo.toml) |
| Supersedes | None |

## Context and options

The [first change](https://github.com/brody-0125/velox/commit/662be4f413ccd214b12f150ed843e2213b591ed5) described responsibilities in a guide while keeping packages directly under `crates/`. That layout preserved existing paths. The [second change](https://github.com/brody-0125/velox/commit/6be158e3f0e5710f1c50171c8514db4240fe3057) made those responsibilities visible when browsing the filesystem. These are the two layouts visible in the history. No build-time advantage was measured.

## Decision

Keep one Cargo workspace. Group packages under `signals`, `runtime`, `observability`, `delivery` and `platform`. Keep package identities, features, binary names and Rust module boundaries intact. Directory names help readers find packages. Cargo manifests define dependency direction. For example, the VSS adapter consumes IPC types from the runtime directory.

## Consequences and migration

Commands using `cargo test -p velox-runtime` keep working. Tools passing a manifest path must use [the new runtime manifest](../../crates/runtime/velox-runtime/Cargo.toml). Fixture includes, benchmark references and source links move with the packages. Rebuild image evidence because source paths participate in the inventory. A rollback must restore the directory layout and its references together. This move changed no persisted record format.

## Verification

The [hosted run](https://github.com/brody-0125/velox/actions/runs/52468122490) exercised the workspace, native loopback, Collector recovery and offline image. The [dependency table](../design/README.md#direct-package-dependencies) records the 22 normal and two development edges after the move. Compare package names and edge kinds rather than absolute paths when reproducing the check.
