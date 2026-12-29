# Velox design baseline

English / [한국어](README.ko.md)

This is the behavioral reference for the first internal refactors after [PR #72](https://github.com/brody-0125/velox/pull/72). The reference revision is [da71a57](https://github.com/brody-0125/velox/tree/da71a57da102f1a28f49189c5bc79f633795793a), the merge of [6be158e](https://github.com/brody-0125/velox/commit/6be158e3f0e5710f1c50171c8514db4240fe3057). Both commits have the same source tree. The scope is synthetic Linux replay and separately exercised library paths. Hardware timing, fleet behavior and production deployment remain unverified.

Use the [package layout](../package-layout.md) to locate a file, [architecture](../architecture.md) to trace a process and the following pages to decide what a change must preserve.

| Area | Review question | Invariant prefix |
| --- | --- | --- |
| [Signals](signals.md) | Can an invalid reading become a valid zero after conversion? | SIG |
| [Runtime](runtime.md) | What happens when a reader falls behind or a rule traps? | RUN |
| [Observability](observability.md) | Where can a trace drop, and what survives an export failure? | OBS |
| [Delivery](delivery.md) | Which event may leave the device, and what proves acceptance? | DEL |
| [Platform](platform.md) | Which clock, network and policy evidence remains usable? | PLT |

## Direct package dependencies

Each row names the consumer and its immediate workspace dependencies. Names omit the common `velox-` prefix. Follow the package link to inspect its manifest. The table excludes third-party crates and process launches.

| Package | Normal | Development only |
| --- | --- | --- |
| [canonical-validate](../../crates/signals/velox-canonical-validate/Cargo.toml) | — | — |
| [contracts](../../crates/signals/velox-contracts/Cargo.toml) | — | — |
| [vss-adapter](../../crates/signals/velox-vss-adapter/Cargo.toml) | canonical-validate, shm-ipc, os-adapters | — |
| [runtime](../../crates/runtime/velox-runtime/Cargo.toml) | canonical-validate, shm-ipc, os-adapters, wasm-host, metrics-ns, spool | contracts, ota-audit |
| [shm-ipc](../../crates/runtime/velox-shm-ipc/Cargo.toml) | metrics-ns | — |
| [wasm-host](../../crates/runtime/velox-wasm-host/Cargo.toml) | — | — |
| [metrics-ns](../../crates/observability/velox-metrics-ns/Cargo.toml) | — | — |
| [metrics-exporter](../../crates/observability/velox-metrics-exporter/Cargo.toml) | metrics-ns, os-adapters, bridge, contracts, spool | — |
| [bridge](../../crates/delivery/velox-bridge/Cargo.toml) | egress-guard, os-adapters, spool | — |
| [spool](../../crates/delivery/velox-spool/Cargo.toml) | — | — |
| [egress-guard](../../crates/delivery/velox-egress-guard/Cargo.toml) | contracts | — |
| [zenoh-sys](../../crates/delivery/velox-zenoh-sys/Cargo.toml) | bridge | — |
| [os-adapters](../../crates/platform/velox-os-adapters/Cargo.toml) | bearer-arbiter | — |
| [bearer-arbiter](../../crates/platform/velox-bearer-arbiter/Cargo.toml) | — | — |
| [ota-audit](../../crates/platform/velox-ota-audit/Cargo.toml) | — | — |

At #73 there were 22 normal internal edges. The workspace now has 21 normal and two development-only internal edges. There are no internal build dependencies. The runtime uses the contract and audit packages directly for the [golden vector example](../../crates/runtime/velox-runtime/examples/phase3_vectors.rs). Both remain development-only for the runtime.

Three distinctions matter when reading this table.

- The runtime launches the VSS executable as a child. The two packages have no direct Cargo edge. Build both for the [default replay](../../scripts/run-local-replay.sh).
- Runtime and exporter both import sampling from metrics-ns. The runtime no longer pulls in the exporter, bridge, egress guard or contracts through normal edges. See [ADR 0003](../decisions/0003-sampling.md).
- The native Zenoh package depends on the bridge to implement its sink interface. The bridge can build without the native library. A dependency diagram alone cannot show the direction of a send.

## Baseline evidence

The [workspace job for da71a57](https://github.com/brody-0125/velox/actions/runs/52469743131/job/162318250836) reported passing results for the 30 tests linked in these five pages. Select a test name to open its source file and search for that function. The links follow the current checkout. Use the pinned snapshot above to inspect the original implementation.

## Compare a proposed change

From an existing checkout with the pinned toolchain and locked dependencies available, inspect the baseline in a separate worktree. Use a fresh path.

```bash
git worktree add --detach ../velox-baseline da71a57da102f1a28f49189c5bc79f633795793a
for checkout in ../velox-baseline .; do
  (cd "$checkout" && cargo tree --locked --offline --workspace -e normal --prefix depth)
done
```

For each affected invariant, run the named test in both checkouts. For example, run `cargo test --locked --offline -p velox-spool lost_receipt_cannot_clear_the_unknown_batch_or_allow_a_second_send` and confirm a test actually ran. Each row links a regression test to one behavior. Check the assertions before extending a result to other inputs. Consult [verification](../validation.md) for optional native and AOT profiles.

Record the two revisions, features, platform, observed outcomes and any skipped checks in the PR. Compare semantic states, counts and ordering. Process IDs, nonces, elapsed times and the freshness of initially valid samples can vary. Source path changes also affect the image inventory. This snapshot establishes no performance threshold.

Keep the snapshot link fixed. Update the current behavior and tests together, following the [decision record](../decisions/README.md) rules for retiring an invariant.
