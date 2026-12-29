# Runtime CI

English / [한국어](ci-verification.ko.md)

The [verification workflow](../.github/workflows/pr-ci.yml) runs on pull requests, pushes to `main`, and manual dispatches. The workspace, native loopback, Collector recovery and offline image jobs run independently. In-progress verification can be canceled by another run for the same pull request. A different pull request, a push to `main`, or a manual dispatch does not share that group. The manual release-evidence workflow remains separate and does not deploy.

## Read a verification run

1. Open the run summary. Each job checks that its actual Git `HEAD` matches the Actions event SHA. On pull requests, Actions checks out the synthetic merge candidate. The `workspace` and `native-zenoh` jobs also compare the merge commit's ordered parents with the event's base and head SHAs. A mismatch fails the job before it runs tests.
2. Compare runner image, Rust compiler, and `Cargo.lock` digest before comparing timings. This record identifies the tested revision. Review changes to the workflow itself separately.
3. Open the job's named steps for timings and failures. `workspace` checks formatting, Clippy, Rust and Python tests, golden outputs, local replay, and AOT-only behavior. `native-zenoh` builds the pinned native dependency and tests actual loopback. The workspace timeout is 25 minutes. Native loopback has a 15-minute timeout.
4. `offline-image` builds the event revision, checks the installed files and runs the AOT image with networking disabled. It has a 35-minute timeout and retains [signed runtime evidence](image-evidence.md) for 14 days. The inventory is specific to that image ID. Keep the fingerprint and image ID from the capture log separately for verification.
5. `collector-recovery` fetches two digest-pinned Docker images and runs the [isolated OTLP outage test](time-retention.md#restart-a-real-collector-during-an-outage). Its log reports the number of distinct restored batches, spans and deduplicated retries. The timeout is 10 minutes. The namespace clock tests and long-duration runs remain local.

GitHub documents [pull request merge-ref semantics](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#pull_request), [concurrency groups](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency), and [job summaries](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-commands#adding-a-job-summary).

## Compiler cache

The workspace CI job uses a checksum-pinned [Mozilla sccache 0.12.0](https://github.com/mozilla/sccache/releases/tag/v0.12.0) compiler wrapper when a compatible archive is available, or when a trusted push to `main` can seed a new cache. There is no Cargo download cache. Native Zenoh and release evidence do not use the compiler cache.

- Pushes to `main` can restore and save compiler artifacts; saving is permitted only after the full workspace checks pass. Pull requests targeting `main` query the cache directory for a compatible, main-scoped key, reject a matching entry in the pull request’s own merge ref, and request only an exact restore. Cache metadata access is read-only. If the check is unavailable or no key qualifies, the direct compiler runs. Pull requests never save caches. Other PRs do not use the cache. The workflow does not persist checkout credentials.
- Compatibility keys include runner OS, architecture, image identifier and version, the pinned Rust compiler and sccache versions, and a digest covering the lockfile, toolchain and cache configuration. A commit suffix distinguishes archives. A compatible older archive can be restored, but sccache decides which entries to reuse using compiler inputs. A restored archive does not imply a compiler hit.
- A failed wrapper setup also falls back to the direct compiler. If sccache loses communication with its server at runtime, the wrapper falls back to the local compiler for that error. Cache setup, statistics and uploads do not replace or suppress correctness checks.
- All runs use a fresh Cargo target directory and locked dependencies; incremental compilation is disabled for the workspace job. CI archives only the disposable sccache store (configured limit: 768 MiB; save rejected if the apparent directory size exceeds 1 GiB). No credentials, Cargo home, target directory, replay data, or release evidence are archived.
- For an uncached check, open Actions → Runtime verification → Run workflow and leave Run workspace verification without the compiler cache enabled. The workflow runs the same checks; it defaults to no cache for manual dispatches.

Read the job summary for archive policy and Rust compile hits/misses. Compare the named restore, setup, Clippy, workspace test and save step durations instead of using a restore as evidence that the build was accelerated.

## Initial GitHub-hosted measurements

Each experiment compared three jobs on the same candidate commit and Ubuntu image `20261214.36.1`. Times are job execution seconds, excluding queue time; there was one triplet per cache type.

| Experiment | No cache | Cold cache | Warm cache | Archive |
| --- | ---: | ---: | ---: | ---: |
| [Cargo registry downloads](https://github.com/brody-0125/velox/actions/runs/51039123465) | 350 s | 267 s | 246 s | 41,868,486 bytes |
| [Rust compiler artifacts](https://github.com/brody-0125/velox/actions/runs/51043227396) | 291 s | 281 s | 135 s | 449,683,995 bytes |

Registry fetch took 3 seconds in all three jobs. Warm restore added 2 seconds, and cold save took 3 seconds. The shorter total job time does not show that the dependency fetch improved; the registry cache was not adopted.

In the compiler trial, warm restore took 5 seconds, setup took 1 second, and cold save took 9 seconds. Clippy took 70 / 64 / 20 seconds across the three jobs, and the Rust workspace test step took 128 / 116 / 51 seconds. The warm arm passed the check for real Rust compiler cache hits; exact hit counts were not retained from that run. The warm job was about 54% shorter than no-cache on that same source snapshot.

This is not a typical speedup estimate and does not verify reuse across source revisions. To check reuse across commits, wait for a normal `main` build to populate the cache. Choose a small Rust-only PR that preserves the lockfile, toolchain and workflow. Compare it with an uncached run of the same revision on the same runner image. If dispatch cannot target the identical candidate SHA, report only the observed PR hit/miss counts and do not compare performance. Record fallbacks, cache archive size and separate lookup, compilation and test costs.

Run checkout verifier tests locally with `python3 -m unittest discover -s scripts/tests -p test_ci_checkout.py -v`.
