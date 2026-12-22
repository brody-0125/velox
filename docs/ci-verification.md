# Local lab CI

The [verification workflow](../.github/workflows/pr-ci.yml) runs on pull requests, pushes to `main`, and manual dispatches. It keeps the `workspace` and `native-zenoh` checks independent. In-progress verification can be canceled by another run for the same pull request. A different pull request, a push to `main`, or a manual dispatch does not share that group. The manual release-evidence workflow remains separate and does not deploy.

## Read a verification run

1. Open the run summary. Each job checks that its actual Git `HEAD` matches the Actions event SHA. On pull requests, Actions checks out the synthetic merge candidate, not the source branch head. Each job checks the merge commit's ordered parents against the event's base and head SHAs; this works even with a shallow checkout. A mismatch fails the job before it runs tests.
2. Compare runner image, Rust compiler, and `Cargo.lock` digest before comparing timings. This record identifies what the job tested; it does not attest to the integrity of a pull request's own code.
3. Open the job's named steps for timings and failures. `workspace` checks formatting, Clippy, Rust and Python tests, golden outputs, local replay, and AOT-only behavior. `native-zenoh` builds the pinned native dependency and tests actual loopback. Their timeouts are 25 and 15 minutes, respectively.

GitHub documents [pull request merge-ref semantics](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#pull_request), [concurrency groups](https://docs.github.com/en/actions/how-tos/write-workflows/choose-when-workflows-run/control-workflow-concurrency), and [job summaries](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-commands#adding-a-job-summary).

## Measure before adding a cache

In [one baseline run](https://github.com/brody-0125/velox/actions/runs/51032916453), `workspace` took 341 seconds and `native-zenoh` took 57 seconds. The workspace spent 92 seconds in Clippy, 146 in Rust workspace tests, 41 in local replay, and 33 in the AOT evidence step. This is one observation, not a speed benchmark. Canceling superseded PR runs can save runner work; it does not make a completed run faster.

No Actions cache is introduced. To evaluate one, measure several matched cache-off and cache-on runs for the same commit and runner image, and include restore/save overhead and cache size. Keep clean, locked builds available and do not treat a cache hit as test evidence.

Run the checkout verifier tests locally with `python3 -m unittest discover -s scripts/tests -p test_ci_checkout.py -v`.
