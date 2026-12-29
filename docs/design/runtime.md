# Runtime

English / [한국어](runtime.ko.md)

[Design baseline](README.md) / [Source map](../package-layout.md#runtime)

## Process boundaries

The [CLI](../../crates/runtime/velox-runtime/src/cli.rs) validates the complete finite input before publishing. It rejects a zero boot nonce and limits input to 16 MiB. That input limit does not bound the total memory needed for parsed records, frames and Wasmtime.

The [observer loop](../../crates/runtime/velox-runtime/src/cli/observer.rs) reports readiness only after attachment. A busy or empty ring does not reset the idle timer. Metrics emits one final summary while each other runtime role flushes one line per frame.

The sentinel evaluates each frame once in `observe` and serializes its scored observation directly. The other runtime readers use `Catalog::local_record`. Preserve the distinct JSON fields (`quality` for the sentinel and `signal_quality` for diagnostics) and the order of quarantine reporting, audit writes and output.

```mermaid
flowchart TD
    A[Validated input] --> B{Invocation}
    B -->|sealed| C[Seal memfd]
    C --> D[Launch one reader]
    D --> E{Child succeeded?}
    E -->|No| F[Stop replay]
    E -->|Yes| G{Readers left?}
    G -->|Yes| D
    G -->|No| H[Complete]
    B -->|rt_collector| I[Publish to named ring]
    I --> J[Independent reader cursors]
```

The [sealed supervisor](../../crates/runtime/velox-runtime/src/cli/sealed_replay.rs) passes a descriptor to each child and waits for it to finish. Earlier files can remain after a failed run. Use a new output directory and check the verifier result. The VSS executable must be present beside the other binaries.

| Path | Ownership and progress | Observable cost |
| --- | --- | --- |
| Sealed replay | Each reader has a private cursor over immutable frames. | A slow child delays later readers. Their quality results can differ as time passes. |
| Named POSIX SPMR | Cooperating processes own role leases. Writes can replace the oldest retained frame. | Readers can miss frames. Rebind after a generation change. |
| In-process SPSC | One producer and consumer share a bounded ring. | A full ring rejects the new write. |

The [POSIX reader](../../crates/runtime/velox-shm-ipc/src/posix_spmr.rs) checks slot versions during reads. The last reported overrun cursor is process-local. After a restart, summing these deltas cannot reconstruct a continuous loss history. See [mapping permissions](../posix-payload-permissions.md) for the limits of cooperative access.

## Rules and recovery

The runtime supplies eligible observations to the [pooled Wasm host](../../crates/runtime/velox-wasm-host/src/pooled_host.rs). Default limits include 1,000,000 fuel units, 32 memory pages and a 25 ms execution timeout. These settings do not guarantee a wall-clock deadline. The runtime forwards `jit` and `aot` features explicitly. The image loads verified precompiled code in the AOT-only profile.

When the host quarantines a rule, the sentinel withholds its score. Other readers can continue processing frames. A failed child process instead stops the sealed supervisor. [Lifecycle readiness](../observer-lifecycle.md) describes process dependencies. [Subscription freshness](../subscription-freshness.md) separately describes a source and signal.

[Finite providers](../signal-providers.md) share batch preparation across both v1 publishers. The separate measurement API preserves source positions and timing evidence.

## Invariants

| ID | Behavior to preserve | Regression test |
| --- | --- | --- |
| RUN-01 | Reject mutable, incomplete or inconsistent snapshots before using them. | [`rejects_mutable_partial_truncated_and_inconsistent_snapshots`](../../crates/runtime/velox-shm-ipc/src/sealed.rs) |
| RUN-02 | An SPMR reader can overrun independently of other readers. | [`independent_consumers_and_overrun`](../../crates/runtime/velox-shm-ipc/src/spmr_ring.rs) |
| RUN-03 | A concurrent overwrite cannot produce a successful torn read. | [`concurrent_overwrite_never_torn`](../../crates/runtime/velox-shm-ipc/src/spmr_ring.rs) |
| RUN-04 | A failed reload preserves the active instance. | [`normal_pooled_and_failed_reload_preserves_instance`](../../crates/runtime/velox-wasm-host/src/pooled_host.rs) |
| RUN-05 | A trapped, quarantined sentinel emits no usable score and leaves the other consumer operational. | [`trap_quarantine_never_emits_score_and_other_consumer_continues`](../../crates/runtime/velox-runtime/tests/offline_runtime.rs) |
| RUN-06 | A missing required ring prevents readiness. | [`missing_required_ring_fails_without_reporting_ready`](../../crates/runtime/velox-runtime/tests/lifecycle_cli.rs) |

## Finite measurement replay

[ADR 0002](../decisions/0002-measurement.md) isolates the
[host receiver](../measurement-replay.md) from the default replay.

| ID | Behavior | Regression |
| --- | --- | --- |
| RUN-07 | Withdrawals consume their position and revoke the candidate until recovery. | [Shared withdrawal](../../crates/runtime/velox-runtime/tests/measurement_replay.rs) |
| RUN-08 | A source restart fences silent siblings. A duplicate never extends the TTL. | [E17 and E18](../../tests/embedded/test_measurement_replay.py) |
