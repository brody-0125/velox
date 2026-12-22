# Rust compiler cache experiment

The [experiment workflow](../.github/workflows/compiler-cache-experiment.yml) measures whether restoring Rust compiler artifacts with [Mozilla sccache v0.12.0](https://github.com/mozilla/sccache/releases/tag/v0.12.0) reduces CI time. This is separate from the [registry dependency cache experiment](cargo-cache-experiment.md), which restores downloads but still recompiles. Neither experiment changes [ordinary PR CI](../.github/workflows/pr-ci.yml) or release workflows.

## Run a matched trial

1. Open or reopen a same-repository draft PR that changes the compiler-cache workflow, or push an update that changes that file. On later pushes, the job compares the old and new PR heads and skips the trial if the workflow did not change. If either commit is missing from the full checkout (for example, after a force push), the selection job fails rather than silently skipping the trial. It does not run on pushes to `main` or on forks.
2. Use the no-cache job to measure a clean build without a wrapper. The cold job checks for a fresh key, starts sccache with an empty local cache, and saves compiler artifacts after all correctness checks pass. The warm job waits for both jobs, verifies matching runner image and checkout metadata, and requires an exact restore before starting sccache. All three use the same locked dependency fetch, pinned Rust compiler, empty build directories, and disabled incremental compilation. They run Clippy, workspace tests, golden and replay checks, Python tests, and AOT-only checks. Native Zenoh verification remains in ordinary CI.
3. Accept results only when all three jobs pass in the same attempt. The cold job must report Rust cache misses and cache writes; the warm job must report Rust compile hits. A successful Actions restore alone does not show that a compiler reused any artifact. Restore or save failures, unexpected runner changes, or cache errors invalidate the comparison. If a repeat is justified, choose **Re-run all jobs** so the keys and all three arms use the new run attempt.

Only the job-local sccache store is archived. Its configured limit is 768 MiB, and the workflow stops if the apparent directory size exceeds 1 GiB before save. No build directory, Cargo dependency store, credentials, lab outputs, or release evidence is part of the archive. The experiment uses the upstream Linux x64 binary and checks its SHA-256 before running it.

## Compare costs and reuse

| Metric | Source |
| --- | --- |
| Cold lookup, warm restore, cold save | Named Actions step durations |
| Compiler cache installation and startup | `Install and start pinned local sccache` step duration |
| Clippy, tests, replay and AOT time | The corresponding step durations |
| Total job execution time | Job start and completion timestamps; omit queue time |
| Rust compile hits and misses, writes, and cache errors | Job summary; counts cover all verification commands |
| Local cache tree and archive size | Job summary for apparent tree bytes, cache action log for transferred archive bytes when reported |

Compare warm and cold totals separately against no-cache. This keeps the cost of populating the cache visible instead of counting only the faster side of a hit. Also compare the individual compilation-heavy steps; not every rustc invocation is cacheable, and test execution and native validation do not become cached. Record unreported archive sizes as missing. This trial samples one hosted runner image, not fixed physical hardware or network conditions, and does not establish a typical speedup or a decision to adopt.

References: [sccache configuration](https://github.com/mozilla/sccache/blob/v0.12.0/docs/Configuration.md), [sccache Rust behavior](https://github.com/mozilla/sccache/tree/v0.12.0#rust), and [GitHub Actions dependency caching](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching).
