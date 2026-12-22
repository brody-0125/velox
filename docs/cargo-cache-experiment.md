# Cargo dependency cache experiment

The [experiment workflow](../.github/workflows/cargo-cache-experiment.yml) tests whether restoring the public Cargo registry index and crate archives saves time on a GitHub-hosted runner. It does not change [normal CI](../.github/workflows/pr-ci.yml), test native Zenoh, or authorize adding a cache to normal CI.

## Run one matched trial

1. Open a same-repository draft pull request that changes the experiment workflow. The workflow runs when the pull request opens or reopens, not for every push. It is not a required check. Run one trial before deciding whether another is useful.
2. Read the three job summaries. The no-cache and cold-cache jobs start with empty dependency and build directories. The no-cache job makes no cache calls. The cold-cache job looks up a fresh key, downloads and tests dependencies normally, then saves an archive only after all checks pass. The warm-cache job waits for both, requires an exact restore, and runs locked offline fetch before the same checks. An exact hit alone does not count as passing.
3. Verify that all three ran against the same checkout, runner architecture and image version, Rust compiler, and lockfile. The warm job rejects differing checkouts, image identifiers, and run attempts before restoring. A cache miss, skipped job, failing check, or inconsistent runner metadata is not a valid comparison. If a retry is warranted, choose **Re-run all jobs**, not **Re-run failed jobs**. Run ID and attempt keep the new cold key separate from prior attempts.

The experiment caches only `registry/index` and `registry/cache` in job-specific Cargo homes, which excludes Cargo credentials, configuration files, extracted sources, build outputs, and native dependencies. All arms rebuild the workspace. They run formatting, Clippy, Rust workspace tests, Python tests, golden differential tests, local replay, and AOT-only checks. The normal CI workflow still runs its own native Zenoh checks.

## Read the timings

Record the following from the Actions run before comparing the arms:

| Metric | Where to read it |
| --- | --- |
| Cold lookup and warm restore (seconds) | `Look up cold key or restore warm cache` step duration |
| Cold save (seconds) | `Save cold cache` step duration |
| Cold miss and warm exact hit | Each job summary |
| Locked fetch (seconds) | `Fetch locked Rust dependencies` step duration |
| Size | The registry tree size in the job summary (uncompressed); use the cache action log for archive bytes if available |
| Individual verification checks (seconds) | Each verification step duration |
| Job execution time (seconds) | Job start and completion timestamps, excluding time waiting for a runner |

Compare the warm restore time plus offline fetch time against no-cache fetch time. Report cold lookup plus save as cache-population overhead. Keep those comparisons separate from total job time, which includes environment setup and unaffected checks. Record archive size as not observed if the service does not report it; the registry tree size is not a substitute.

Matching runner images does not guarantee identical hardware load or network performance. One passing triplet can rule out an obviously slow cache or justify more trials, but it cannot establish typical speed or justify adoption on its own. Reassess only after comparing enough valid trials to distinguish a consistent effect from runner noise; doing so requires a separate decision.

References: [GitHub Actions dependency caching](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching) and [The Cargo Book: Cargo Home](https://doc.rust-lang.org/cargo/guide/cargo-home.html#caching-the-cargo-home-in-ci).
