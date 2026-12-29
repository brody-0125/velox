# Review acceptance for offline replay evidence

English / [한국어](runtime-acceptance-review.ko.md)

Use this checklist to review whether a result from the synthetic observation
runtime supports a particular acceptance criterion. Keep the criterion, the
observed result, and the evidence scope separate. A passing test or a local
readiness state does not qualify a target system.

## Distinguish readiness, data availability, and health

| Question | Local evidence | Limit of the claim |
| --- | --- | --- |
| Are the required resources open? | The [observer lifecycle](observer-lifecycle.md) reports `READY` after configuration and resource initialization. | `READY` does not imply that an observation has arrived. |
| Is an eligible observation available? | The separate [subscription freshness](subscription-freshness.md) API reports an eligible value in its `Fresh` state. | A ready observer and a fresh subscription value are different observations. The subscription is opt-in and does not change the observer CLI. |
| What does the health evidence establish? | A lifecycle transition or a recorded local test establishes the reported state or tested outcome within its own scope. | Neither alone establishes sustained service health, external availability, or target behavior. |

The reviewer records these three questions separately. Do not claim eligibility
from resource readiness, or infer a broader health result from a single eligible
value.

## Distinguish time metadata from time evidence

The [clock evidence contract](clock-evidence.md) separates capture time from
local ingest time. Ingest metadata alone does not establish capture age.
The clock tracker depends on caller-supplied synchronization observations; a
local state is not independent verification of the external clock.

The numeric examples in the clock and [subscription](subscription-freshness.md)
guides illustrate local contracts using specific inputs. They do not define
approved acceptance limits. A review must record the applicable criterion's
source, revision, and scope separately from these examples. If a criterion
depends on unavailable external requirements or measurements, leave its
target-dependent result unverified.

## Account for partial test coverage

A link to a test is not evidence that the test ran. Before interpreting its
result, the reviewer checks the actual run, revision, and specific assertion
covered.

| Proposed review criterion | Existing local test reference | What the reference establishes | Remaining evidence category |
| --- | --- | --- | --- |
| Distinguish resource initialization from data availability. | [Lifecycle CLI tests](../crates/runtime/velox-runtime/tests/lifecycle_cli.rs) and [lifecycle guide](observer-lifecycle.md). | The documented missing-object startup behavior has a local CLI verification path. | The reference does not establish eligibility of an observation or sustained service health. Separate data-availability and health evidence is needed for those claims. |
| Distinguish capture-time evidence from ingest metadata. | [Clock unit tests](../crates/platform/velox-os-adapters/src/clock.rs) and [clock evidence guide](clock-evidence.md#verify-the-local-contract). | The guide identifies local fixtures for time-evidence handling; the reference supports review of the module's contract. | A test covering one metadata behavior is not evidence of every linked claim. Independent external clock and target evidence is unavailable in this review. |
| Distinguish a subscription value from observer startup. | [Subscription API tests](../crates/runtime/velox-runtime/tests/subscription.rs) and [subscription guide](subscription-freshness.md). | The documented synthetic API tests cover expiry and value eligibility among other local behaviors. | The API is opt-in; its tests do not establish integration into the observer CLI or an external service. |

The table identifies proposed review criteria and existing test references.
It contains no newly executed results. Use each test reference only for the
claim that its observed assertions support. Mark other linked claims as
partially covered or unverified, and identify the remaining evidence category.

## Record the review

Use the [requirements-to-evidence traceability work](https://github.com/brody-0125/velox/issues/47)
to retain the relationship between a criterion, a test, and its result. For
each reviewed criterion, complete this checklist:

- [ ] Record the criterion reference, source revision, and scope. If an
  external source is unavailable, record that limitation instead of
  reconstructing the missing requirement.
- [ ] Identify whether the criterion is a proposed design assumption, an
  illustrative example, or an approved requirement. Do not assign approval
  based on a test result.
- [ ] Identify which of resource readiness, data eligibility, service health,
  or time metadata the claim concerns.
- [ ] Identify the existing local test and its relevant assertion. When the
  test covers only part of the claim, record the reason and the evidence
  category still needed.
- [ ] Record the actual result, checked-out revision, and evidence reference
  if the test ran. Otherwise mark it unverified. Do not convert a skipped
  or unavailable check to a pass.
- [ ] Preserve the scope of the result. A passing synthetic replay check does
  not establish an external target criterion.

The [advisory evidence guide](evidence-ci.md) defines the report's local
coverage states and distinguishes cases where a stage did not run.
The [offline review gates](offline-evidence-gates.md) inspect synthetic
records rather than grant approval. The existing release decision remains
`HOLD`; this checklist changes neither that decision nor runtime behavior.
