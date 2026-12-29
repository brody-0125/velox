# Render an offline vehicle blueprint

English / [한국어](vehicle-blueprint-renderer.ko.md)

The renderer generates a conceptual diagram and its textual alternative from
a validated [synthetic blueprint catalog](vehicle-blueprint.md). It uses only
the Python standard library. It neither connects to a network nor creates
executable vehicle configuration.

## Generate SVG and HTML

From the repository root, run:

```sh
python3 scripts/render_blueprint.py blueprints/examples/reference-v1.json --output-dir /tmp/velox-blueprint-v1
python3 scripts/render_blueprint.py blueprints/examples/reference-v2.json --output-dir /tmp/velox-blueprint-v2
```

Each output directory contains `blueprint.svg` (standalone diagram) and
`blueprint.html` (standalone document with the diagram and accessible tables).
No external fonts, scripts, images, stylesheets or service are needed. The
HTML tables list the scope and catalog, components, networks, relationships,
observation capabilities and evidence sources.

Use a new, nonexistent output directory; the renderer refuses an existing
directory instead of overwriting previous artifacts. The
renderer validates the whole input against the semantic profile before
writing either artifact, and exits nonzero on invalid input. It does not
delete prior output on failure. The default profile is the committed
observation profile; pass `--profile PATH` for the corresponding versioned
profile.

## Interpret the diagram

The left and right columns contain logical components and networks,
respectively. Only explicitly listed component/network relationships are
drawn; lines do not imply physical topology, location or direction. An
unknown relationship is shown as dotted and is not proof of connectivity.
Absent relationships are not drawn.

The legend distinguishes evidence states (declared, observed, verified,
unknown) and availability (supported, unsupported, unknown). These
dimensions are independent, and the status is written as text as well as
represented through styling. Evidence states describe fixture claims, not
independent physical verification. Each capability lists its semantic key,
component, availability, evidence state and evidence reference. The revision,
catalog versions and scope accompany the diagram.

## Optional presentation order

Supply a separate JSON file with either or both order lists:

```json
{
  "component_order": ["environment_source", "collector"],
  "network_order": ["logical_network"]
}
```

Pass it as `--layout PATH`. Lists may include a subset of existing IDs;
unlisted IDs follow in lexicographic order. The default is lexicographic
throughout. Invalid IDs and duplicate IDs are rejected. This hint changes
presentation order only, not semantic identity, network membership or
evidence. No physical positions or extra links are inferred.

Identical validated data and order hints yield byte-identical artifacts under
the same renderer version; array ordering does not affect the default output.
Long labels are wrapped, with conservative extra space for wide glyphs and
the full label retained in the diagram title of each node and the HTML table.
Font rasterization may differ between viewers. The built-in layout is small
and deterministic, not a general-purpose graph optimizer; dense relationship
sets can cross. The relationship table provides an exact readable view.

## Verify

```sh
python3 -m unittest discover -s scripts/tests -p 'test_render_blueprint.py' -v
```

Tests exercise both committed examples, deterministic rendering, presentation
hints, unknown and unsupported states, invalid references, escaping and
label wrapping, and empty inventory. No runtime registry, IPC, data contract,
vehicle access or production deployment is involved.
