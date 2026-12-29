# Advisory runtime evidence

English / [한국어](evidence-ci.ko.md)

[Runtime evidence (advisory)](../.github/workflows/evidence-ci.yml) collects evidence for the checked-out commit from public-safe synthetic repository fixtures. It does not replace regular PR verification or the manually collected offline evidence bundle. Do not configure this path-filtered workflow as a required check. It never publishes a release, deploys software, or advances a rollout.

| Trigger | Work |
| --- | --- |
| PR to `main` that changes evidence tooling or fixtures | Bounded synthetic canary and Python tests. No scanner, Rust build, or benchmark. A normal code-only PR still runs just regular verification. |
| Push to `main` that changes the lockfile, a Cargo manifest, or evidence inputs | Synthetic contract check, lockfile inventory, and RustSec advisory scan. Ordinary source-only changes do not schedule this scan. |
| Weekly at Saturday 19:23 UTC (Sunday 04:23 Korea time), or manual dispatch on the default branch | The same checks plus the existing local ring and synthetic dictionary benchmarks. Schedules use the default branch and GitHub may delay them. |

The path list is deliberately narrow on pull requests so lockfile edits do not start a second security job on every dependency PR. The merge-time scan covers declared dependency changes; the weekly run refreshes RustSec even when the repository has not changed. Use a manual run for a release-evidence review or to refresh after a dependency advisory.

## Read the artifacts

Download the artifact within seven days. In `coverage.json`, compare the event SHA with the checkout SHA. Check the runner image, lockfile SHA-256 and hashes of committed inputs before comparing runs. The index contains references to public inputs and excludes private specifications.

Version 2 of `runtime_contract_coverage` identifies each check by a stable `VELOX-EV` ID and records its purpose, committed references and outcome.

| Outcome | Interpretation |
| --- | --- |
| `PASS` | The local check returned the expected outcome. |
| `PARTIAL` | The observation applies only to the host. |
| `SKIPPED` | The trigger did not select the stage. |
| `PENDING` | A partial report lists a selected stage that has yet to start. |
| `BLOCKED` | Checkout verification failed. |
| `ERROR` | Collection failed. |
| `NOT_SUPPORTED` | The implementation is missing. |
| `EXTERNAL_REVIEW` | A reviewer must assess the finding or supply separate evidence. |

When a stage does not run, its top-level record retains `status: NOT_RUN` for compatibility. Read `selected_stages`, `state` and `reason` together to distinguish the cases above. A complete synthetic canary fixture exercises the review path and an incomplete fixture exercises the hold path. HIL requires a separate target run. The release decision remains `HOLD`.

### Inventory and advisory results

On main, scheduled and manual runs, this workflow inventories the Cargo lockfile. Its software bill of materials (SBOM) check reports `NOT_SUPPORTED`. The separate [offline image job](image-evidence.md) produces an inventory for a specific build. For a product SBOM, verify the digest, platform, build features, linked Rust dependencies and operating-system packages against the actual image.

The workflow checks the [official cargo-audit v0.22.0 binary digest](https://github.com/RustSec/rustsec/releases/expanded_assets/cargo-audit/v0.22.0) and records the exact [RustSec advisory database](https://github.com/RustSec/advisory-db) commit used with `--no-fetch`.

 `FINDINGS` includes reported warnings as well as vulnerabilities. `NO_FINDINGS` is specific to that tool, lockfile, and database snapshot. `ERROR` identifies an attempted stage that failed or produced unusable data; this is distinct from a scan that was not selected. Findings list the exact locked package and version, the warning category or vulnerability kind, and the advisory ID if one exists. The report includes totals, up to 25 rows per category (vulnerability or warning), and the number of omitted rows. It does not include raw scanner links or advisory prose. Findings are advisory; collection errors fail this workflow without blocking a merge via branch protection.

The full run saves measurements from the existing in-process ring and synthetic dictionary benchmarks. The outputs are advisory runner observations, not a regression threshold, target timing check, or safety qualification. Compare only similar runner images, compilers, and workloads. Partial structured artifacts are retained after step failures when available; their presence does not turn an `ERROR` into a completed measurement. Unfiltered logs, binary dictionaries, private specifications, and raw telemetry are not uploaded; canceled or hard-timed-out jobs may not reach the upload step.

See GitHub's [event and schedule rules](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule) and [path-filter rules](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#onpushpull_requestpull_request_targetpathspaths-ignore).

## Read the AS-IS / TO-BE report

The evidence artifact includes `report.html` and `report.md` next to the JSON files. Download the artifact from the job summary and open the HTML file locally; it uses no scripts or external resources. The renderer runs even after a collector error where the job has not been canceled. It reports available evidence rather than changing the collector's result.

TO-BE describes what the current event commit actually produced. AS-IS describes one earlier successful `main` run from the same evidence mode, when its artifact is available and verifies against the run's commit. Smoke/PR runs do not fetch previous evidence. The lookup uses read-only Actions access, checks at most one prior artifact, and falls back to an unavailable baseline on expiration, mismatched provenance, or a service problem. New reports use `runtime_contract_coverage` and `VELOX-EV` IDs. The renderer also recognizes prior report keys and artifact names for historical comparisons.

Historical performance deltas require two complete runs in the same mode with matching runner OS, architecture, image version, Rust compiler, benchmark source digests, measurement scope, and workload input shape. These constraints do not establish identical CPU models, hardware load, or a causal performance improvement. RustSec counts describe each run’s observation.

The report compares finding lists only when both scans completed, both lists are complete, and the pinned scanner and advisory database match. A finding disappearing from a scan is not independent proof of remediation. An unavailable or incompatible baseline does not suppress current findings.

The dictionary section compares compression with and without a dictionary on the current holdout. Both measurements come from the same run.

To render a downloaded artifact without contacting GitHub, unpack it locally and run `python3 scripts/render_evidence_report.py PATH_TO_UNPACKED_ARTIFACT` outside an Actions job. This shows all current evidence without a historical comparison.

### Performance graphs

The standalone HTML adds zero-based performance bars with visible values, units, and a separate scale for each panel. Current ring graphs report latency and throughput separately. The within-run dictionary graphs compare compression output bytes and compression time separately, so smaller output does not imply faster compression. The Markdown report retains the measurement tables.

Historical AS-IS / TO-BE graphs appear only when the same comparison checks used by the tables pass. Smoke runs have no performance graphs. On a failed full run, any graphs describe only retained measurements; the job and report still identify the failed stage. Missing, invalid, and entirely zero-valued panels are not plotted. A bar is a measurement, not a performance verdict or target timing evidence.

### Interpret individual measurements

Use the `VELOX-EV` ID to match a result to its [requirement and source references](requirement-traceability.md).

The ring benchmark times one loop iteration per sample: frame creation by itself, or frame creation followed by one push and sequential reads from the registered slots. The displayed percentiles are cycle times in nanoseconds; throughput counts cycles per second, not reads per second. The stalled-reader case writes frames before the reader polls. It checks retained slots and overwritten frames, not timing. See [ring benchmark source](../crates/runtime/velox-shm-ipc/benches/ring_hot_path.rs).

At each Zstandard level, both compressors receive the same held-out batches. The compressed byte totals exclude distribution of the trained dictionary, and the reported time sums compression calls only. Training is measured separately. A batch counts as verified when both decoders produce the original payload. See [dictionary benchmark source](../crates/delivery/velox-bridge/examples/train_local_dictionary.rs).
