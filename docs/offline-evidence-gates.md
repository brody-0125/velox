# Inspect synthetic G1–G7 review records

English / [한국어](offline-evidence-gates.ko.md)

The offline reviewer checks that a pinned [version 2 evidence bundle](evidence-bundles.md)
has a corresponding set of declared synthetic review records. It does not change
the bundle, authenticate reviewers, or authorize a deployment. G1–G7 are local
gate identifiers, not a regulatory or production policy.

## Run a review

On Python 3.11 or later, run this command from the repository root after packaging
your synthetic evidence. Include gate IDs from G1 through G7 in the bundle's
check records. Use an expected generation ID obtained independently of the
bundle under review. For a correction bundle, also pass its immediate predecessor
as `--previous path/to/prior.tgz`.

```sh
python3 scripts/review_evidence_gates.py \
  --bundle example.tgz --reviews review.json \
  --expected-generation "$EXPECTED_GENERATION" --as-of 2026-12-22
```

The review document must contain exactly the fields in this example. Replace the
generation ID with the expected one. This example intentionally supplies one
review, so the result is HOLD if the other gates lack review records.

```json
{
  "scope": "synthetic_offline_review",
  "generation_id": "0000000000000000000000000000000000000000000000000000000000000000",
  "waivable_gates": [],
  "reviews": [
    {
      "gate": "G1", "author": "example-author", "reviewer": "example-reviewer",
      "reviewed_on": "2026-12-20", "outcome": "pass"
    }
  ],
  "exceptions": []
}
```

Use one review per gate, with outcome `pass` or `blocked`. Each gate needs at
least one linked check. All linked checks must have status `recorded`, meaning
an artifact is present, not that the check passed. The reviewer must declare
an identity different from the evidence author's. The tool compares identifiers
case-insensitively but cannot tell who controls them. A date after `--as-of`
does not count as a completed review.

## Record an exception

A synthetic blocked review may carry one exception. List its gate in
`waivable_gates` and supply an exception record with the same `gate`,
an `owner` distinct from the reviewer, a nonempty `reason`, and an
`expires_on` date. An exception expires at the start of that date:
on 2026-12-23 an exception with expiry 2026-12-23 no longer counts.
Gates not listed as waivable cannot use exceptions. Missing or unknown evidence,
missing review, future review, or an author reviewing their own work always
leaves the gate at HOLD, even if the input lists that gate as waivable.

## Read the result

| Exit code | Output | Meaning |
| --- | --- | --- |
| 0 | RECORDS_COMPLETE | All seven synthetic gates have review records or valid exception records. |
| 1 | HOLD | At least one gate has incomplete or unacceptable records. |
| 2 | HOLD with error | The supplied inputs, pinned generation, or bundle verification failed. |

The tool always emits `deployment_authorized: false` and preserves the
bundle's HOLD state. A generation pin verifies which contents the tool inspected;
it does not establish trust in the contents or the declared policy. This is a
local fixture for evaluating record completeness, not an approval workflow,
identity provider, or substitute for reviewer judgment.
