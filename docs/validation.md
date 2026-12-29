# Verification and benchmark results

English / [한국어](validation.ko.md)

## Test scope

These results cover synthetic workloads on development and CI hosts. They do not establish ARM64, hardware-in-the-loop (HIL), or vehicle results. The tables identify the tested revision and verification scope; consult the [runtime CI guide](ci-verification.md) for the workflow configuration.

### Verified CI snapshot

The [23 December 2026 main-branch CI run](https://github.com/brody-0125/velox/actions/runs/51213998719) completed both the workspace and native jobs successfully on revision `85616e7272b3d27eb214079e21d34134fa396ebf`. The checkout-provenance checks passed. The counts below describe that run, not an automatically updated total for later revisions.

| Verification | Observed outcome |
|---|---|
| Default locked Rust workspace | 137 passed, 0 failed, 6 ignored |
| Python offline test suite | 65 passed |
| Native Zenoh-pico loopback tests | 5 passed, 0 failed |
| AOT-only runtime process | 1 explicitly selected test passed |
| Synthetic golden vectors | 20 matched |
| Offline replay verification | Passed |
| Rust formatting and workspace Clippy | Passed |

Count native and AOT-only results separately from the default workspace, because they use different build features. Ignored tests do not count as default passes. This ordinary CI run is not a Full Evidence benchmark run; see the [Evidence CI guide](evidence-ci.md) for report scope and historical comparison rules.

### Follow-up verification snapshot

The [PR #56 verification run](https://github.com/brody-0125/velox/actions/runs/51338685428) tested merge candidate `f9683966f39f7b850eace61a8f60c13be1543d21`. The subsequently merged main revision `ab0e3da64a4dbfb7a632b6e3404e03a7bb29ddfe` has the same Git tree. The checkout was verified in both hosted jobs. These are candidate test results, not a separate measurement of the later main commit.

| Verification | Observed outcome |
|---|---|
| Default locked Rust workspace | 137 passed, 0 failed, 6 ignored |
| Python offline test suite | 84 passed |
| Native Zenoh-pico loopback tests | 5 passed, 0 failed |
| AOT-only runtime process | 1 explicitly selected test passed |
| Committed observation profile inventory | Passed; version, inventory/type/unit and projection count drift controls rejected |
| Synthetic golden comparison and offline replay | Passed |
| Rust formatting and workspace Clippy | Passed |

The separately executed [generated-reader experiment](observation-idl-review.md#generated-readers-across-languages) compares nine terminal reader combinations and 27 typed relay combinations; it is not part of this ordinary CI run. The [requirements trace](requirement-traceability.md) and [acceptance review](runtime-acceptance-review.md) distinguish local implementation evidence from external evidence and unverified criteria. No Full Evidence performance comparison or target qualification is established by this snapshot.

### Initial local verification baseline

The following results were recorded during the initial integration, represented by main revision [`68d116c4`](https://github.com/brody-0125/velox/tree/68d116c4b6871748232eb0dc562b68c3844c4f86). The local environment used Rust 1.100.1 on x86-64 Linux (Debian 13, kernel 6.18.64) but did not expose a reliable CPU model or target resource allocation. The initial [main-branch CI run](https://github.com/brody-0125/velox/actions/runs/51018916997) also passed for that revision. The initial local measurements below are historical observations, not measurements from the newer CI snapshot.

| Verification | Observed outcome |
|---|---|
| Default locked Rust workspace | 78 passed, 0 failed, 5 ignored explicit helper/fixture tests |
| Fresh vendored source with empty Cargo home | 78 passed, 0 failed, 5 ignored; Cargo.lock checksum unchanged |
| Native Zenoh-pico 1.10.2 | 5 passed, including actual TCP loopback, reopen, initial failure, receive overflow and 7,021-byte fragmented batch |
| AOT-only runtime process | 1 explicit test passed; tampered artifact rejected, signed synthetic fixture observed |
| Offline replay | 4 observations across five independent observer roles verified |
| Python offline audit tools | 5 passed |
| Synthetic golden vectors | 20 matched across canonical, event and signed audit contracts |
| Formatting and Clippy | Repository formatting, default workspace and native-feature strict lint passed |
| Canonical artifact | Generated normalized JSON and verified SHA-256 |

Ignored tests include subprocess helpers and explicit cross-profile fixture generation/loading. They are not additional default passes. The Wasmtime standalone AOT fixture was also generated and loaded in a separately verified AOT-only build.

## Reproduce the tests

Fetch locked dependencies before the offline commands:

```bash
cargo fetch --locked
cargo test --locked --offline --workspace
python3 -m unittest discover -s scripts/tests -v
```

### Native Zenoh-pico

The [build script](../scripts/build-zenoh-pico.sh) verifies the source archive for [Zenoh-pico 1.10.2](https://github.com/eclipse-zenoh/zenoh-pico/tree/1.10.2), then builds a static C library. It requires CMake, curl, a C compiler and network access to fetch the pinned source.

```bash
scripts/build-zenoh-pico.sh ./native-zenoh
export ZENOH_PICO_INCLUDE_DIR="$PWD/native-zenoh/install/include"
export ZENOH_PICO_LIB_DIR="$PWD/native-zenoh/install/lib"
cargo test --locked --offline -p velox-zenoh-sys --features ffi -- --test-threads=1
```

The source profile enables unicast peer transport, disables automatic reconnect, and explicitly sets fragmentation and batch sizes. The tests reopen the connection and verify actual payload bytes. A successful publication does not establish onward durable delivery.

### AOT-only runtime

Generate a local test fixture with the compiler feature, then test the separate AOT-only binary:

```bash
cargo run --locked --offline -p velox-runtime --example build_replay_aot -- ./aot-test-fixture
VELOX_RUNTIME_AOT_FIXTURE="$PWD/aot-test-fixture" \
  cargo test --locked --offline -p velox-runtime --no-default-features --features aot --test aot_runtime -- --ignored
cargo tree --locked --offline -p velox-runtime --no-default-features --features aot -e normal
```

The normal AOT dependency graph excludes `cranelift-codegen` and `wasmtime-internal-cranelift`. Shared Cranelift data-structure crates can remain. This fixture verifies local native execution and rejection of tampered bytes, not compatibility across arbitrary platforms.

## Microbenchmark

These measurements belong to the initial local verification baseline above. They are not a matched comparison against the newer CI revision.

The single-thread in-process benchmark measures frame construction, one push and each configured reader's pop cycle. All conditions ran 100,000 iterations in the optimized benchmark profile. Timing includes per-cycle instrumentation. No CPU pinning or hardware real-time scheduling was established.

| Condition | Cycles/s | p50 ns | p95 ns | p99 ns | Max ns |
|---|---:|---:|---:|---:|---:|
| Frame construction only | 13,889,701 | 40 | 41 | 41 | 135,183 |
| SPSC, one reader | 5,966,423 | 100 | 101 | 110 | 1,699,391 |
| SPMR, one reader | 7,006,949 | 100 | 101 | 110 | 221,494 |
| SPMR, four readers | 3,881,365 | 201 | 211 | 220 | 287,032 |

The separate stalled-reader scenario published 10,000 frames into capacity 256 and reported exactly 9,744 displaced entries. It is a queue-accounting test, not a latency result.

Run the benchmark on your machine:

```bash
cargo bench --locked --offline -p velox-shm-ipc --bench ring_hot_path
```

## Zstd dictionary experiment

The following results also belong to the initial local verification baseline.

A 32,768-byte dictionary was trained on 1,024 deterministic synthetic batches and checked against 64 disjoint-seed batches. The holdout contained 539,863 uncompressed bytes. All 64 round trips at each compression level matched exactly.

| Level | No dictionary bytes | Trained dictionary bytes | No dictionary compression ms | Dictionary compression ms |
|---|---:|---:|---:|---:|
| 1 | 101,111 | 80,701 | 7.293 | 6.690 |
| 2 | 103,256 | 82,207 | 6.975 | 9.183 |
| 3 | 103,327 | 81,909 | 8.802 | 10.896 |

The experiment excludes model distribution, transport headers, training amortization and real telemetry. At level 1, the dictionary reduced compressed bytes by approximately 20.2% for this synthetic workload. At levels 2 and 3, compression with the dictionary took longer in this run. Repeated measures on the intended target are needed before choosing a production level.

Reproduce the training and raw metrics:

```bash
scripts/train_zstd_dict.sh ./dictionary-output
```

## What remains unverified

The initial local verification had no Docker runtime. Hosted CI now exercises the offline image and Collector recovery. Neither environment establishes behavior on a physical vehicle, ARM64 target, safety MCU, hardware security module, actual radio network, production camera or Ankaios cluster. No HIL completion or safety qualification is claimed. The evidence workflow must not create synthetic PASS records under a real HIL label.

External hardware evidence can be inventoried with the [unexecuted HIL template](../release/examples/hil-report-template.md). The inventory's exit gate stays HOLD even when files are present; independent evidence review remains necessary.

## Upstream references

- [Rust 1.100.1 release](https://github.com/rust-lang/rust/releases/tag/1.100.1)
- [Wasmtime 51.0.2 source](https://github.com/bytecodealliance/wasmtime/tree/v51.0.2)
- [OpenTelemetry Protocol specification](https://opentelemetry.io/docs/specs/otlp/)
- [Zstandard format and implementation](https://github.com/facebook/zstd)

## Offline source restoration

The vendor script copies the locked dependency sources into a new directory. It uses an empty Cargo home and a separate target directory to run the workspace with Cargo networking disabled.

```bash
scripts/verify-offline-vendor.sh ./offline-vendor
```

The initial local verification baseline recorded above includes a clean offline restoration with 78 passing workspace tests. The script records a source-file checksum inventory and checks that Cargo.lock remains unchanged. To create an optional local source archive, pass `--archive` after the new output directory. The generated Cargo source-replacement configuration refers to its build location; if the directory moves, adjust that path and verify again.

The [golden-vector test](../tests/diff/run_phase3_diff.py) compares actual Rust outputs against 20 independently declared synthetic expectations. It does not claim equivalence to an unavailable historical Python implementation.

## Compare replay revisions

On Linux, run `python3 scripts/compare_replay.py BASE_CHECKOUT CANDIDATE_CHECKOUT` with two trusted checkouts. Include `[compare-replay]` in a PR body to run the comparison on the next PR build. This opt-in job compares the base with the merge candidate.

Both release builds replay 128 frames on one runner. The timing fixture extends 100 ms TTLs to 60 seconds to isolate scheduling noise. Ordinary tests retain the real boundary. The script checks frame order, values, scores, states and counters, ignoring boot timestamps, ages and histogram buckets. It alternates execution order, discards two warm-up pairs and reports 20 pairs including startup, Wasm compilation and local writes. Inspect median and nearest-rank p95 in milliseconds and the median paired percentage change. Runner noise and filesystem behavior limit how far these observations generalize.

For a stacked change, also include `[compare-design-baseline]` to repeat the comparison against the pinned [design snapshot](design/README.md). Locally, pass its checkout as the third argument. The second comparison reuses the exact candidate binaries and collects fresh samples.
