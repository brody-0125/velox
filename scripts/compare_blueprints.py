#!/usr/bin/env python3
"""Compare validated offline synthetic vehicle blueprint declarations."""
import argparse
import hashlib
import html
import json
from pathlib import Path

from validate_blueprint import KEY, PROFILE, read_json, validate

KINDS = ("components", "networks", "relationships", "capabilities")
ALIAS_KINDS = ("components", "networks", "semantic_keys")


def _digest(value):
    return hashlib.sha256(
        json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    ).hexdigest()


def _semantic(profile):
    # The blueprint validator checks references, not the semantic profile's
    # own inventory uniqueness or the metadata used in this comparison.
    index = {}
    for row in profile["observations"]:
        if not isinstance(row, dict) or not isinstance(row.get("key"), str) or not KEY.fullmatch(row["key"]):
            raise ValueError("invalid semantic profile key")
        if row["key"] in index:
            raise ValueError(f"duplicate semantic profile key: {row['key']}")
        for field in ("domain", "applicability", "value_type", "unit", "implementation",
                      "verification", "vehicle_availability"):
            if not isinstance(row.get(field), str) or not row[field].strip():
                raise ValueError(f"semantic profile {row['key']}: missing {field}")
        if not isinstance(row.get("source"), dict) or not row["source"]:
            raise ValueError(f"semantic profile {row['key']}: missing source")
        index[row["key"]] = row
    return index


def _aliases(document, inventories):
    """Validate explicit, one-to-one review assertions; never infer aliases."""
    result = {kind: {} for kind in ALIAS_KINDS}
    if document is None:
        return result
    if not isinstance(document, dict) or set(document) != {"schema_version", "aliases"} or (
            document["schema_version"] != "1.0" or not isinstance(document["aliases"], list)):
        raise ValueError("invalid alias document")
    for row in document["aliases"]:
        if not isinstance(row, dict) or set(row) != {"kind", "before", "after", "review_reference"}:
            raise ValueError("invalid alias fields")
        kind, old, new, reference = (row[k] for k in ("kind", "before", "after", "review_reference"))
        if not all(isinstance(v, str) for v in (kind, old, new, reference)) or (
                kind not in result or not KEY.fullmatch(old) or not KEY.fullmatch(new)
                or old == new or not reference.strip()):
            raise ValueError("invalid reviewed alias")
        left, right = inventories[kind]
        # Never hide an existing entity, or merge two old entities into one.
        if old not in left or old in right or new not in right or new in left:
            raise ValueError(f"alias {kind} {old} -> {new}: not an exclusive rename")
        if old in result[kind] or any(existing["after"] == new for existing in result[kind].values()):
            raise ValueError(f"alias {kind}: aliases must be one-to-one")
        result[kind][old] = row
    return result


def _identity(row, kind, aliases=None):
    aliases = aliases or {k: {} for k in ALIAS_KINDS}

    def mapped(category, name):
        return aliases[category].get(name, {}).get("after", name)

    if kind == "relationships":
        return (mapped("components", row["component_id"]), mapped("networks", row["network_id"]))
    if kind == "capabilities":
        return (mapped("components", row["component_id"]), mapped("semantic_keys", row["semantic_key"]))
    return (mapped(kind, row["id"]),)


def _pair(left, right, kind, aliases):
    """Match stable IDs first, then unique logical identities."""
    left = dict(left)
    right = dict(right)
    pairs = []
    for name in sorted(left.keys() & right.keys()):
        pairs.append((left.pop(name), right.pop(name)))
    right_by_identity = {_identity(row, kind): name for name, row in right.items()}
    for name in sorted(list(left)):
        counterpart = right_by_identity.get(_identity(left[name], kind, aliases))
        if counterpart in right:
            pairs.append((left.pop(name), right.pop(counterpart)))
    pairs.extend((left[name], None) for name in sorted(left))
    pairs.extend((None, right[name]) for name in sorted(right))
    return pairs


def _snapshot(row, blueprint, semantic):
    if row is None:
        return None
    snapshot = {"record": row, "evidence": next(
        (value for value in blueprint["evidence"] if value["id"] == row["evidence_id"]), None)}
    if "semantic_key" in row:
        snapshot["semantic"] = semantic[row["semantic_key"]]
    return snapshot


def _known(record):
    return record["status"] != "unknown" and record.get("availability", "known") != "unknown"


def _reviewed_aliases(before, after, kind, aliases):
    matches = []
    if kind in ("components", "networks"):
        candidates = ((kind, "id"),)
    elif kind == "relationships":
        candidates = (("components", "component_id"), ("networks", "network_id"))
    else:
        candidates = (("components", "component_id"), ("semantic_keys", "semantic_key"))
    for category, field in candidates:
        entry = aliases[category].get(before[field])
        if entry is not None and entry["after"] == after[field]:
            matches.append(entry)
    return matches


def _facets(kind, before, after, aliases):
    a, b = before["record"], after["record"]
    facets = []
    if a["id"] != b["id"]:
        facets.append("identifier_change")
    if a.get("label") != b.get("label"):
        facets.append("label_change")
    if a.get("role") != b.get("role") or a.get("family") != b.get("family"):
        facets.append("component_or_network_change")
    if a.get("component_id") != b.get("component_id") or a.get("network_id") != b.get("network_id"):
        facets.append("relationship_change")
    if a.get("semantic_key") != b.get("semantic_key"):
        facets.append("semantic_key_change")
    if a.get("availability") != b.get("availability"):
        facets.append("declared_availability_change")
    if a["status"] != b["status"] or before["evidence"] != after["evidence"] or (
            a["evidence_id"] != b["evidence_id"]):
        facets.append("evidence_change")
    if kind == "capabilities":
        sa, sb = before["semantic"], after["semantic"]
        if any(sa.get(f) != sb.get(f) for f in ("value_type", "unit")):
            facets.append("type_or_unit_change")
        if any(sa.get(f) != sb.get(f) for f in ("domain", "applicability", "source")):
            facets.append("semantic_definition_change")
        if sa.get("implementation") != sb.get("implementation"):
            facets.append("implementation_change")
        if sa.get("verification") != sb.get("verification"):
            facets.append("semantic_verification_change")
        if sa.get("vehicle_availability") != sb.get("vehicle_availability"):
            facets.append("semantic_availability_change")
    reviews = _reviewed_aliases(a, b, kind, aliases)
    if reviews:
        facets.append("reviewed_rename")
    return facets, reviews


def compare(before, after, before_profile, after_profile, alias_document=None):
    """Return deterministic declaration-level comparison; no vehicle inference."""
    for label, blueprint, profile in (("AS-IS", before, before_profile), ("TO-BE", after, after_profile)):
        errors = validate(blueprint, profile)
        if errors:
            raise ValueError(f"{label} invalid blueprint: " + "; ".join(errors))

    semantics = (_semantic(before_profile), _semantic(after_profile))
    indexes = [{kind: {row["id"]: row for row in doc[kind]} for kind in KINDS}
               for doc in (before, after)]
    inventories = {kind: (indexes[0][kind], indexes[1][kind]) for kind in ("components", "networks")}
    inventories["semantic_keys"] = semantics
    aliases = _aliases(alias_document, inventories)

    same_scope = (before["profile_id"] == after["profile_id"]
                  and {k: v for k, v in before["scope"].items() if k != "coverage"}
                  == {k: v for k, v in after["scope"].items() if k != "coverage"})
    complete = before["scope"]["coverage"] == after["scope"]["coverage"] == "complete"
    comparable = same_scope and complete
    reason = ("same synthetic scope; both declare complete inventory" if comparable else
              "profile identity or applicability differs" if not same_scope else
              "one or both inventories have partial or unknown coverage")

    def info(doc, profile):
        return {"profile_id": doc["profile_id"], "revision": doc["revision"], "scope": doc["scope"],
                "catalog": doc["catalog"], "blueprint_sha256": _digest(doc),
                "semantic_profile_sha256": _digest(profile)}

    baseline, candidate = info(before, before_profile), info(after, after_profile)
    changes = []
    for kind in KINDS:
        for old, new in _pair(indexes[0][kind], indexes[1][kind], kind, aliases):
            old_snapshot = _snapshot(old, before, semantics[0])
            new_snapshot = _snapshot(new, after, semantics[1])
            review = []
            if old is None:
                change = "added_declaration" if comparable else "unknown_coverage"
                facets = ["presence"]
                basis = reason
            elif new is None:
                confirmed = comparable and _known(old)
                change = "removed_declaration" if confirmed else "unknown_coverage"
                facets = ["presence"]
                basis = reason if not comparable else (
                    "prior evidence and availability are known; declaration missing from complete inventory"
                    if confirmed else "prior evidence or availability was unknown")
            else:
                facets, review = _facets(kind, old_snapshot, new_snapshot, aliases)
                if not facets:
                    continue
                change = "changed_declaration" if same_scope else "non_comparable"
                basis = "matched stable ID or logical identity" if same_scope else reason
            changes.append({"entity": kind, "change": change, "facets": facets, "basis": basis,
                            "before_revision": before["revision"], "after_revision": after["revision"],
                            "before": old_snapshot, "after": new_snapshot, "reviewed_aliases": review})
    return {"schema_version": "1.0", "scope": "synthetic_declarations_only",
            "as_is": baseline, "to_be": candidate,
            "comparison": {"same_scope": same_scope, "complete_inventory": complete,
                           "comparable_presence": comparable, "reason": reason,
                           "scope_changes": sorted(k for k in before["scope"] if before["scope"][k] != after["scope"][k]),
                           "catalog_changes": sorted(k for k in before["catalog"] if before["catalog"][k] != after["catalog"][k])},
            "alias_sha256": _digest(alias_document) if alias_document is not None else None,
            "changes": changes}


def to_markdown(report):
    def safe(value):
        return (html.escape(str(value), quote=True).replace("|", "&#124;")
                .replace("\n", "&#10;").replace("\r", "&#13;")
                .replace("[", "&#91;").replace("]", "&#93;").replace("`", "&#96;"))

    def brief(snapshot):
        if snapshot is None:
            return "No declaration in input"
        record = snapshot["record"]
        result = [f"ID={record['id']}", f"evidence={record['status']}"]
        for key in ("label", "role", "family", "component_id", "network_id", "semantic_key", "availability"):
            if key in record:
                result.append(f"{key}={record[key]}")
        if snapshot["evidence"]:
            evidence = snapshot["evidence"]
            result += [f"source={evidence['reference']} ({evidence['version']})"]
        if "semantic" in snapshot:
            semantic = snapshot["semantic"]
            result += [f"{key}={semantic[key]}" for key in (
                "domain", "applicability", "value_type", "unit", "implementation", "verification", "vehicle_availability")]
            result.append(f"semantic source={json.dumps(semantic['source'], sort_keys=True)}")
        return safe("; ".join(result))

    lines = ["# Vehicle blueprint revision comparison", "",
             "Synthetic declarations only. This report does not establish physical topology, vehicle availability, or production compatibility.",
             "", "## AS-IS and TO-BE", ""]
    for label, key in (("AS-IS", "as_is"), ("TO-BE", "to_be")):
        item = report[key]
        lines.append(f"- {label}: {safe(item['profile_id'])}, revision {item['revision']}; "
                     f"catalog {safe(json.dumps(item['catalog'], sort_keys=True))}; "
                     f"coverage {safe(item['scope']['coverage'])}.")
    lines.extend(["", f"Presence comparison: {safe(report['comparison']['reason'])}."])
    for field in ("scope_changes", "catalog_changes"):
        values = report["comparison"][field]
        lines.append(f"- {safe(field)}: {safe(', '.join(values) if values else 'none')}")
    lines.extend(["", "## Changes", ""])
    if not report["changes"]:
        lines.append("No declaration differences in the compared inputs.")
    else:
        lines += ["| Entity | Change | Facets | AS-IS | TO-BE | Basis |",
                  "| --- | --- | --- | --- | --- | --- |"]
        for row in report["changes"]:
            basis = row["basis"]
            if row["reviewed_aliases"]:
                basis += "; reviewed alias: " + ", ".join(a["review_reference"] for a in row["reviewed_aliases"])
            lines.append(f"| {safe(row['entity'])} | {safe(row['change'])} | {safe(', '.join(row['facets']))} "
                         f"| {brief(row['before'])} | {brief(row['after'])} | {safe(basis)} |")
    lines.extend(["", "A removed declaration means inventory removal under comparable declared scope only; "
                  "unknown coverage is not proof of removal. Runtime implementation and evidence status are independent.",
                  ""])
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--before-profile", type=Path, default=PROFILE)
    parser.add_argument("--after-profile", type=Path, default=PROFILE)
    parser.add_argument("--aliases", type=Path)
    parser.add_argument("--format", choices=("json", "markdown"), default="json")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    try:
        inputs = (args.before, args.after, args.before_profile, args.after_profile)
        aliases = read_json(args.aliases) if args.aliases else None
        report = compare(*(read_json(path) for path in inputs), alias_document=aliases)
        output = (json.dumps(report, indent=2, sort_keys=True, ensure_ascii=False) + "\n"
                  if args.format == "json" else to_markdown(report))
        if args.output:
            protected = [p.resolve() for p in inputs + ((args.aliases,) if args.aliases else ())]
            if args.output.resolve() in protected or (args.output.exists() and any(
                    args.output.samefile(path) for path in protected)):
                raise ValueError("output must not overwrite an input")
            args.output.write_text(output, encoding="utf-8")
        else:
            print(output, end="")
        return 0
    except (OSError, ValueError, TypeError) as error:
        parser.exit(1, f"comparison failed: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
