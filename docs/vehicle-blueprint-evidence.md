# Blueprint evidence and CI

English / [한국어](vehicle-blueprint-evidence.ko.md)

The blueprint evidence command validates a synthetic configuration, generates
an offline diagram and accessible HTML view, and writes a versioned receipt.
It compares revisions only when an explicit baseline is supplied. It does
not establish that a real vehicle implements any declared observation.

## Reproduce

Run the following command from a clean checkout at the revision you want to record.

```sh
python3 scripts/collect_blueprint_evidence.py blueprints/examples/reference-v2.json \
  --baseline blueprints/examples/reference-v1.json \
  --output-dir /tmp/velox-blueprint-evidence --require-checkout
```

Use a new, nonexistent output directory. The command validates both inputs
and their referenced profiles before writing. Use `--profile` and
`--baseline-profile` for independently versioned corresponding semantic
profiles. Without an explicit baseline, the receipt records NOT_RUN and the
report states why. If declared coverage or applicability is incomparable,
the receipt records NOT_COMPARABLE even though a comparison report may
be useful. Invalid inputs exit nonzero. Partial local source snapshots
can omit `--require-checkout`; the receipt then cannot claim exact checkout
provenance.

The receipt records input SHA-256 digests, profile and catalog revisions,
evidence sources, tool source digests, Python version, the actual Git
checkout and artifact digests. In CI, the checked-out commit must agree
with the expected event SHA, and tracked files must not differ.

## Artifact contents

- `blueprint.svg` and `blueprint.html`: current validated conceptual view.
- `comparison.json` and `comparison.md`: explicit supplied revision comparison
  (JSON is omitted without a baseline). The baseline is the committed
  synthetic revision, not an inferred historical production configuration.
- `receipt.json`: input identity, checkout evidence, validation status and
  artifact digests.

Ordinary workspace CI executes the blueprint tests and validates both
committed examples. The advisory Evidence CI workflow also generates an
independent blueprint artifact for catalog, semantic profile, renderer,
comparison or evidence-tool changes. It uses the committed synthetic
revision 1 and revision 2 inputs; their output is not a historical
performance comparison. Performance and security evidence remain separate.
The blueprint job requires an exact checkout and uploads its output only
after successful collection.

The receipt covers catalog artifacts only.
