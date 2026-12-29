# Architecture decision records

English / [한국어](README.ko.md)

An architecture decision record (ADR) explains a choice that future maintainers may need to revisit. The [design baseline](../design/README.md) describes current behavior. [Engineering notes](../engineering-notes.md) cover experiments and open questions.

## Index

| ID | Decision | Status | Evidence |
| --- | --- | --- | --- |
| [0006](0006-scored-evidence.md) | Complete a local scored replay independently of rule health | Proposed | [Verification](../replay-verification.md) |
| [0001](0001-workspace-groups.md) | Group packages by responsibility and preserve Cargo identities | Accepted, recorded retrospectively | [PR #72](https://github.com/brody-0125/velox/pull/72) |
| [0002](0002-measurement.md) | Preserve measurement evidence through finite replay | Accepted for P0 | [Contract](../measurement-replay.md) |
| [0003](0003-sampling.md) | Share sampling in metrics-ns | Proposed | [Compatibility test](../../crates/observability/velox-metrics-exporter/tests/sampling.rs) |
| [0004](0004-ingestion-quality.md) | Share numeric ingestion rules | Proposed | [Signal boundary cases](../design/signals.md#boundary-example) |
| [0005](0005-spool-writer.md) | Run HTTP journal operations on a bounded writer | Proposed | [Writer checks](https://github.com/brody-0125/velox/actions/runs/52477883705) |

## When to write one

| Change | Record |
| --- | --- |
| Move code inside a package with identical external behavior | Update the source map and tests if needed. The PR can explain the move. |
| Transfer sampler ownership across packages, change the default feature set or introduce a new native dependency | Open an ADR describing dependency direction, affected builds and compatibility. |
| Change a freshness rule, loss policy, receipt interpretation, resource limit contract or persisted format | Identify the affected invariant IDs and document migration and failure behavior in an ADR. |
| Compare two implementations with no decision yet | Keep measurements in validation or engineering notes. Link them when a choice is made. |

The sampling proposal traces OBS-02 and OBS-04 to the comparison steps in the design baseline.

## Lifecycle

1. Copy the [template](template.md) to `NNNN-short-title.md` using the next unused four-digit number. Add an index row. Resolve collisions before merge. Never recycle an existing ID.
2. Start as Proposed. Identify the decision owner, affected packages, observed constraint, alternatives actually considered and the cost of keeping the current design. Link tests or measurements and mark any missing evidence.
3. Mark Accepted when the maintainer agrees to the choice in review. Link the decision PR and separately track implementation. Acceptance alone does not change the current design page. Mark a declined proposal Rejected and retain its reasoning.
4. When behavior lands, update the relevant design page, tests and source map in the same change. If a guarantee changes, retain the old ID as retired, name its replacement and link the ADR. Preserve IDs for wording fixes.
5. To reverse an accepted choice, publish a new record. Mark the former record Superseded only after the replacement is accepted. Link both directions and update the index. Preserve historical reasoning apart from factual corrections and links.

For retrospective records, cite the merged change and its revision. Separate observable consequences from later interpretation. Leave undocumented alternatives or motivations explicitly unknown.
