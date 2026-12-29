# Compare offline vehicle blueprint revisions

English / [한국어](vehicle-blueprint-diff.ko.md)

The comparison tool reports differences between two validated synthetic
blueprint catalogs. The comparison operates on declared inventories and
referenced semantic profiles, not on measured vehicle availability, physical
topology, or runtime compatibility.

## Run a comparison

From the repository root, compare the committed synthetic examples:

```sh
python3 scripts/compare_blueprints.py \
  blueprints/examples/reference-v1.json \
  blueprints/examples/reference-v2.json \
  --format json --output /tmp/blueprint-diff.json

python3 scripts/compare_blueprints.py \
  blueprints/examples/reference-v1.json \
  blueprints/examples/reference-v2.json \
  --format markdown --output /tmp/blueprint-diff.md
```

Without `--output`, the tool writes its report to standard output. It does
not modify input files. Validation errors exit nonzero without a report.
Both input blueprints must pass the blueprint validator against the
corresponding semantic profile. Use `--before-profile PATH` and
`--after-profile PATH` to compare independently versioned semantic profiles;
both default to the committed profile.

The JSON report records both input profile identifiers, revisions, scope,
catalog references, deterministic SHA-256 digests of the JSON document
content, comparison scope and change records. Digests canonicalize object
key ordering while preserving array order; they are not raw-file hashes.
Markdown presents the same comparison in a human-readable table.

## Match identities and classify changes

Components and networks match by stable IDs. Relationships and capabilities
match by stable row IDs first, then by their logical identities (component
and network, or component and semantic key). A changed row identifier alone
does not remove and re-add the logical relationship. A matching identifier
does not establish unchanged semantics: the tool reports changed endpoints,
labels, semantic keys, type or unit strings, source definitions, declared
availability, implementation and verification as independent facets.

Presence comparisons require the same synthetic profile ID, an identical
applicability scope (excluding coverage), and two complete declared
inventories. The report uses these change categories:

| Category | Meaning |
| --- | --- |
| `added_declaration` | A new declaration in a comparable inventory; its availability can still be unknown. |
| `removed_declaration` | A declaration with known prior evidence and, for a capability, known declared availability is missing from the comparable complete inventory. This is not proof that a physical vehicle no longer provides the capability. |
| `unknown_coverage` | A missing or new declaration cannot establish a reliable presence change because scope, declared coverage, or prior status is insufficient. |
| `changed_declaration` | A matched declaration differs within the same synthetic scope. |
| `non_comparable` | A matched declaration differs across different profile identity or applicability scope; the difference is descriptive, not a revision claim. |

Coverage is a catalog declaration, not a measure of completeness on any
physical vehicle. The tool never treats unknown as unsupported or as proof
of absence. Each change includes the source evidence record, if supplied,
and the respective semantic definition for a capability. The comparison
does not authenticate evidence or upgrade its status. Type and unit changes
compare the supplied catalog metadata, not conversion compatibility.

## Reviewed aliases

If names change, the caller can supply an explicit alias file using
`--aliases PATH`. For example, the following fictional semantic key change
is an assertion backed by a review reference:

```json
{
  "schema_version": "1.0",
  "aliases": [
    {
      "kind": "semantic_keys",
      "before": "ambient_air_temperature",
      "after": "air_temperature",
      "review_reference": "synthetic-catalog-review-1"
    }
  ]
}
```

This file only applies if the old key is exclusive to the AS-IS profile and
the new key is exclusive to the TO-BE profile. The tool also accepts
`components` and `networks` aliases under the same one-to-one rule. It rejects
aliases that hide existing identities or combine multiple old entities with
one new entity. A supplied reference records a caller's review assertion;
the tool does not authenticate the review. The report marks reviewed renames
and still reports any changed type, unit or semantic definition. Without an
explicit alias, it does not claim that two renamed identities are equivalent.

## Verify

```sh
python3 -m unittest discover -s scripts/tests -p 'test_compare_blueprints.py' -v
```

The tests exercise identical declarations, the committed synthetic revisions,
known and unknown removal conditions, differing scopes, aliases, stable
relationships, independent profile drift, source and evidence distinctions,
deterministic ordering, CLI output and invalid inputs. The comparison tool
adds no runtime dependency or vehicle connectivity.
