#!/usr/bin/env python3
"""Render a validated synthetic blueprint without external assets or dependencies."""

import argparse
from html import escape
from pathlib import Path
import textwrap
import unicodedata

from validate_blueprint import PROFILE, read_json, validate

DISCLAIMER = "Conceptual synthetic topology only — not physical wiring or a vehicle configuration."
COLORS = {"declared": "#245a86", "observed": "#286344", "verified": "#4c4178",
          "unknown": "#606a75", "unsupported": "#963c25"}
DASHES = {"declared": "", "observed": "9 3", "verified": "", "unknown": "2 5"}
WIDTH = 1120
BOX_WIDTH = 402
LINE_HEIGHT = 22


def xml(value):
    """Reject XML-incompatible text rather than silently dropping model content."""
    text = "unknown" if value is None else str(value)
    if any(not (ord(c) in (9, 10, 13) or 0x20 <= ord(c) <= 0xD7FF
                or 0xE000 <= ord(c) <= 0xFFFD or 0x10000 <= ord(c) <= 0x10FFFF)
           for c in text):
        raise ValueError("blueprint contains text that cannot be represented in XML")
    return escape(text, quote=True)


def ordered(items, hints):
    by_id = {row["id"]: row for row in items}
    if (not isinstance(hints, list) or not all(isinstance(value, str) for value in hints)
            or len(set(hints)) != len(hints) or any(value not in by_id for value in hints)):
        raise ValueError("layout order must contain unique existing IDs")
    return [by_id[value] for value in hints + sorted(set(by_id) - set(hints))]


def lines(text, limit):
    # Reserve two columns for a wide glyph to keep labels within their boxes.
    value = str(text)
    if any(unicodedata.east_asian_width(c) in ("W", "F") for c in value):
        limit //= 2
    return textwrap.wrap(value, width=limit, break_long_words=True,
                         break_on_hyphens=False) or [""]


def text_line(x, y, value, css=""):
    return f'<text x="{x}" y="{y}" class="{css}">{xml(value)}</text>'


def svg_document(doc, components, networks, capabilities):
    elements = []
    y = 40

    def paragraph(value, css="", limit=100):
        nonlocal y
        for line in lines(value, limit):
            elements.append(text_line(30, y, line, css))
            y += LINE_HEIGHT

    paragraph("Offline vehicle blueprint", "heading")
    paragraph(f'{doc["profile_id"]} / revision {doc["revision"]}')
    paragraph(DISCLAIMER)
    paragraph(f'Catalog profile {doc["catalog"]["profile_version"]} / registry '
              f'{doc["catalog"]["registry_version"]} / VSS {doc["catalog"]["vss_release"]}')
    paragraph(f'Declared inventory coverage: {doc["scope"]["coverage"]}')
    paragraph("Logical component and network relationships", "heading")
    y += 12
    left_x, right_x = 30, WIDTH - 30 - BOX_WIDTH

    def column(rows, x, kind, detail):
        nonlocal y
        top = y + 25
        boxes, points = [], {}
        for row in rows:
            status = row["status"]
            contents = lines(row["label"], 36) + lines(
                f'{detail}: {row[detail]} / {status}', 36) + lines(
                f'Evidence: {row["evidence_id"] or "unknown"}', 36)
            h = (len(contents) + 1) * LINE_HEIGHT
            points[row["id"]] = top + h // 2
            boxes.append(f'<g id="{kind}-{row["id"]}"><title>{xml(row["label"])}</title>'
                         f'<rect x="{x}" y="{top}" width="{BOX_WIDTH}" height="{h}" rx="8" '
                         f'fill="#ffffff" stroke="{COLORS[status]}" stroke-width="2"/>')
            for i, line in enumerate(contents):
                boxes.append(text_line(x + 12, top + (i + 1) * LINE_HEIGHT, line))
            boxes.append("</g>")
            top += h + 20
        if not rows:
            boxes.append(text_line(x, top + LINE_HEIGHT, "No entries declared."))
            top += 2 * LINE_HEIGHT
        return boxes, points, top

    elements.extend([text_line(left_x, y, "Components", "heading"),
                     text_line(right_x, y, "Networks", "heading")])
    left, left_points, left_bottom = column(components, left_x, "component", "role")
    right, right_points, right_bottom = column(networks, right_x, "network", "family")
    relationships = sorted(doc["relationships"], key=lambda row: row["id"])
    for row in relationships:
        status = row["status"]
        elements.append(
            f'<g id="relationship-{row["id"]}"><title>{xml(row["id"])}: {xml(status)}</title>'
            f'<line x1="{left_x + BOX_WIDTH}" y1="{left_points[row["component_id"]]}" '
            f'x2="{right_x}" y2="{right_points[row["network_id"]]}" stroke="{COLORS[status]}" '
            f'stroke-width="2" stroke-dasharray="{DASHES[status]}"/></g>')
    elements.extend(left + right)
    y = max(left_bottom, right_bottom) + 26
    paragraph("Relationship evidence (listed links only)", "heading")
    if not relationships:
        paragraph("No logical relationships declared.")
    for row in relationships:
        paragraph(f'{row["id"]}: {row["component_id"]} / {row["network_id"]} '
                  f'/ {row["status"]} / evidence {row["evidence_id"] or "unknown"}')
    paragraph("Observation capabilities", "heading")
    if not capabilities:
        paragraph("No observation capabilities declared.")
    previous = None
    for row in capabilities:
        if previous != row["component_id"]:
            previous = row["component_id"]
            paragraph(previous, "heading")
        elements.append(f'<g id="capability-{row["id"]}">')
        status = row["availability"]
        color = COLORS["unsupported"] if status == "unsupported" else COLORS[row["status"]]
        elements.append(f'<circle cx="18" cy="{y - 5}" r="5" fill="{color}"/>')
        paragraph(f'{row["semantic_key"]}: {status}; evidence state {row["status"]}')
        paragraph(f'Evidence: {row["evidence_id"] or "unknown"}')
        elements.append("</g>")
    paragraph("Evidence legend and sources", "heading")
    paragraph("Declared (solid), observed (dashed), verified (solid), unknown (dotted).")
    paragraph("Availability: supported, unsupported, unknown (independent of evidence).")
    paragraph("Evidence states are fixture claims; no independent physical verification is implied.")
    for row in sorted(doc["evidence"], key=lambda row: row["id"]):
        elements.append(f'<g id="evidence-{row["id"]}">')
        paragraph(f'{row["id"]}: {row["kind"]}, {row["status"]}, version {row["version"]}')
        paragraph(f'Reference: {row["reference"]}')
        paragraph(f'Scope: {row["scope"]}')
        elements.append("</g>")
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {y + 15}" '
            f'width="{WIDTH}" height="{y + 15}" role="img" aria-labelledby="diagram-title diagram-desc">'
            f'<title id="diagram-title">{xml(doc["profile_id"])} revision {doc["revision"]}</title>'
            f'<desc id="diagram-desc">{xml(DISCLAIMER)} Relationships, capabilities and source evidence '
            'are also listed as text in this diagram and in the standalone HTML tables.</desc>'
            '<style>text{font:15px monospace;fill:#172b3d}.heading{font-weight:bold;'
            'font-size:17px}</style><rect width="100%" height="100%" fill="#f6f8fb"/>'
            + "\n".join(elements) + "</svg>\n")


def table(caption, columns, rows):
    if not rows:
        return f"<h2>{xml(caption)}</h2><p>No entries declared.</p>"
    head = "".join(f'<th scope="col">{xml(name)}</th>' for name, _ in columns)
    body = "".join("<tr>" + "".join(
        f"<td>{xml(row[field])}</td>" for _, field in columns) + "</tr>" for row in rows)
    return (f'<div class="table-wrap"><table><caption>{xml(caption)}</caption>'
            f"<thead><tr>{head}</tr></thead><tbody>{body}</tbody></table></div>")


def html_document(doc, svg, components, networks, capabilities):
    result = [
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">",
        f'<title>{xml(doc["profile_id"])} revision {doc["revision"]}</title>',
        '<meta name="viewport" content="width=device-width, initial-scale=1">',
        "<style>body{font:1rem/1.5 system-ui,sans-serif;max-width:80rem;margin:auto;padding:1rem;"
        "color:#172b3d;background:white}svg{max-width:100%;height:auto}"
        "caption{font-weight:bold;text-align:left;padding:.8em 0}table{border-collapse:collapse;width:100%;"
        "margin-bottom:1rem}th,td{border:1px solid #adb9c4;padding:.5em;text-align:left;overflow-wrap:anywhere}"
        "th{background:#eef3f9}.table-wrap{overflow-x:auto}</style></head><body><main>",
        f'<h1>{xml(doc["profile_id"])} / revision {doc["revision"]}</h1><p>{xml(DISCLAIMER)}</p>',
        '<p>Evidence statuses: declared, observed, verified, unknown. Availability is independent: '
        'supported, unsupported, unknown. An unknown declaration is not proof of absence. '
        'Evidence states are fixture claims, not independent physical verification.</p>',
        '<p>The following conceptual diagram has a complete textual alternative in the tables below.</p>',
        svg.replace('role="img" aria-labelledby="diagram-title diagram-desc"',
                    'aria-hidden="true"'),
        table("Scope and catalog", [("Field", "field"), ("Value", "value")],
              [{"field": key, "value": value} for key, value in
               sorted({**doc["scope"], **doc["catalog"], "schema_version": doc["schema_version"]}.items())]),
        table("Components", [("ID", "id"), ("Label", "label"), ("Role", "role"),
                             ("Evidence state", "status"), ("Evidence ID", "evidence_id")], components),
        table("Networks", [("ID", "id"), ("Label", "label"), ("Family", "family"),
                           ("Evidence state", "status"), ("Evidence ID", "evidence_id")], networks),
        table("Logical relationships", [("ID", "id"), ("Component", "component_id"), ("Network", "network_id"),
                                        ("Evidence state", "status"), ("Evidence ID", "evidence_id")],
              sorted(doc["relationships"], key=lambda row: row["id"])),
        table("Observation capabilities", [("ID", "id"), ("Component", "component_id"), ("Semantic key", "semantic_key"),
                                           ("Availability", "availability"), ("Evidence state", "status"),
                                           ("Evidence ID", "evidence_id")], capabilities),
        table("Evidence sources", [("ID", "id"), ("Kind", "kind"), ("Reference", "reference"), ("Version", "version"),
                                   ("Scope", "scope"), ("State", "status")], sorted(doc["evidence"], key=lambda row: row["id"])),
        "</main></body></html>\n",
    ]
    return "\n".join(result)


def render(doc, profile, layout=None):
    errors = validate(doc, profile)
    if errors:
        raise ValueError("\n".join(errors))
    layout = {} if layout is None else layout
    if not isinstance(layout, dict) or set(layout) - {"component_order", "network_order"}:
        raise ValueError("layout fields must be component_order or network_order")
    components = ordered(doc["components"], layout.get("component_order", []))
    networks = ordered(doc["networks"], layout.get("network_order", []))
    capabilities = sorted(doc["capabilities"], key=lambda row: (row["component_id"], row["semantic_key"], row["id"]))
    svg = svg_document(doc, components, networks, capabilities)
    return svg, html_document(doc, svg, components, networks, capabilities)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("blueprint", type=Path)
    parser.add_argument("--profile", type=Path, default=PROFILE)
    parser.add_argument("--layout", type=Path, help="Optional JSON presentation-order hints")
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args()
    try:
        doc, profile = read_json(args.blueprint), read_json(args.profile)
        layout = read_json(args.layout) if args.layout else None
        if args.layout and layout is None:
            raise ValueError("layout must be an object")
        svg, html = render(doc, profile, layout)
        args.output_dir.mkdir(parents=True, exist_ok=False)
        (args.output_dir / "blueprint.svg").write_text(svg, encoding="utf-8")
        (args.output_dir / "blueprint.html").write_text(html, encoding="utf-8")
    except (OSError, ValueError, TypeError) as error:
        parser.exit(1, f"render failed: {error}\n")
    print("Rendered synthetic blueprint.svg and blueprint.html")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
