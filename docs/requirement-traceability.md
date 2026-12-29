# Review requirements-to-evidence traceability

English / [한국어](requirement-traceability.ko.md)

The local requirement inventory connects the advisory evidence checks to
implementation references and review status. It covers the public-safe
synthetic replay only. It does not substitute for an external specification,
independent review, or release authorization.

## Render a matrix

Use Python 3.11 or later and Git. From the repository root, run:

```sh
python3 scripts/render_requirement_trace.py \
  --inventory release/examples/runtime-requirements.json \
  --expected-sha "$(git rev-parse HEAD)"
```

The command prints a Markdown table. Without a coverage artifact, all local
verification outcomes remain unverified.

To review a downloaded [advisory evidence artifact](evidence-ci.md), use a
checkout of the artifact's run revision that you have obtained independently
from the run record. Set `RUN_SHA` to its full 40-character commit SHA and
`COVERAGE_JSON` to the local path of the extracted `coverage.json`. Set
`ARCHIVE_REF` to a reviewer-supplied run identifier (including the attempt or
archive identifier when available). Distinct runs of the same revision should have distinct
references. Run:

```sh
python3 scripts/render_requirement_trace.py \
  --inventory release/examples/runtime-requirements.json \
  --expected-sha "$RUN_SHA" \
  --coverage "$COVERAGE_JSON" \
  --archive-ref "$ARCHIVE_REF" \
  --format markdown
```

Select `--format json` for machine-readable rows. The script compares the
expected SHA with the actual checkout and the artifact's recorded checkout.
The renderer accepts coverage schema v2 only. Use the renderer from a
separate tool checkout when reviewing an older run revision. Pass
`--repo /path/to/run-checkout` and point `--inventory` to the intended
local inventory. The renderer checks that the event, evidence mode, selected
stages, check identifiers, and outcomes agree. It also checks that referenced files are present at that
revision. Multiple evidence sources can refer to the same committed file;
the renderer checks that file once. Inventory references and row identifiers
must still be unique. The resulting matrix records the revision and
reviewer-supplied run/archive reference alongside each linked evidence result.
The reference is required with coverage and omitted when coverage is absent. A schema mismatch, missing reference, duplicate identifier,
or inconsistent stage outcome causes exit status 2.

The script records the reference as an assertion. It does not retrieve the
artifact or verify that the reference identifies the supplied file. Obtain
the input from a run you trust; matching a recorded SHA is a consistency check, not a
signature or independent proof of execution. In particular, an archived report
can establish a local observation only for the revision and scope it describes.

## Read the rows

Each row specifies a locally maintained `VELOX-REQ` ID, its scope, source
availability, implementation references, verification method, evidence
reference, derived status, and rationale. The evidence reference uses the
existing `VELOX-EV` identifiers described in the
[Evidence CI guide](evidence-ci.md). These identifiers are distinct from
externally supplied specification identifiers.

| Derived status | Interpretation |
| --- | --- |
| `implemented` | The linked local check reported a completed PASS at the checked revision. This is not a blanket fulfillment verdict. |
| `partially_covered` | The linked check reported a partial observation, such as host-scoped measurements. |
| `unverified` | No report is supplied, the check did not run, collection failed, or the check is unsupported. |
| `external_review_required` | The evidence calls for separate review or the requirement is outside the available local source material. |
| `not_applicable` | The stated requirement does not apply to the synthetic replay. |

Do not enter a manually assigned status in the inventory. The script derives
status from the available evidence, and rejects a PASS for a skipped,
pending, or blocked stage. An external-review or out-of-scope row cannot
become implemented by attaching a local result. A row with
`source_material: unavailable` does not assert that the row represents a
verified external requirement.

The bundled inventory is an example of the runtime's advisory checks, not a
complete external requirements catalog. Private specifications and their
identifiers are not included. Add a local reference only after deciding its
scope and available verification method. Keep missing external material
explicitly unavailable, and leave the overall release decision at HOLD.

The [evidence bundle](evidence-bundles.md) and
[synthetic gate reviewer](offline-evidence-gates.md) remain independent:
a recorded artifact is not a passing check, and neither a valid matrix nor
complete synthetic review records authorize deployment.

## Verify changes

Run the focused tests from the repository root:

```sh
python3 -m unittest discover -s scripts/tests -p 'test_requirement_traceability.py' -v
```

The fixtures exercise local PASS, partial and unavailable observations,
duplicate IDs, invalid stage transitions, missing references, revision mismatch,
missing and distinct run/archive references, and both output formats. They do not perform a physical qualification or
contact an external service.
