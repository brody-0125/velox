#!/usr/bin/env python3
"""Validate an offline logical blueprint against the committed semantic profile."""
import argparse
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROFILE = ROOT / "canonical_model/observation-profile.v1.json"
KEY = re.compile(r"[a-z][a-z0-9_]*\Z")
STATUSES = {"declared", "observed", "verified", "unknown"}
AVAILABILITY = {"supported", "unsupported", "unknown"}
EVIDENCE_KINDS = {"synthetic_fixture", "public_reference"}


def read_json(path):
    """Reject duplicate object keys rather than silently replacing a definition."""
    def pairs(items):
        obj = {}
        for key, value in items:
            if key in obj:
                raise ValueError(f"duplicate JSON key: {key}")
            obj[key] = value
        return obj
    return json.loads(Path(path).read_text(encoding="utf-8"), object_pairs_hook=pairs,
                      parse_constant=lambda s: (_ for _ in ()).throw(ValueError(f"invalid constant: {s}")))


def validate(blueprint, profile):
    errors = []

    def fields(obj, expected, location):
        if not isinstance(obj, dict) or set(obj) != set(expected):
            errors.append(f"{location}: invalid fields")
            return False
        return True

    def nonempty(value):
        return isinstance(value, str) and bool(value.strip())

    def key(value):
        return isinstance(value, str) and KEY.fullmatch(value) is not None

    def choice(value, options):
        return isinstance(value, str) and value in options

    def indexed(rows, expected, label):
        result = {}
        if not isinstance(rows, list):
            errors.append(f"{label}: expected array")
            return result
        for i, row in enumerate(rows):
            loc = f"{label}[{i}]"
            if not fields(row, expected, loc):
                continue
            row_id = row["id"]
            if not key(row_id):
                errors.append(f"{loc}: invalid id")
                continue
            if row_id in result:
                errors.append(f"{label}: duplicate id {row_id}")
                continue
            result[row_id] = row
        return result

    if not fields(blueprint, {"schema_version", "profile_id", "revision", "scope", "catalog",
                              "evidence", "components", "networks", "relationships", "capabilities"},
                  "blueprint"):
        return errors
    if blueprint["schema_version"] != "1.0":
        errors.append("blueprint: unsupported schema_version")
    if not key(blueprint["profile_id"]) or type(blueprint["revision"]) is not int or blueprint["revision"] < 1:
        errors.append("blueprint: invalid profile identity or revision")
    scope = blueprint["scope"]
    if fields(scope, {"classification", "make", "model", "model_year_start", "model_year_end",
                      "market", "configuration", "coverage"}, "scope"):
        if scope["classification"] != "synthetic":
            errors.append("scope: only synthetic profiles are supported")
        for name in ("make", "model", "market", "configuration"):
            if scope[name] is not None and not nonempty(scope[name]):
                errors.append(f"scope: invalid {name}")
        lo, hi = scope["model_year_start"], scope["model_year_end"]
        if (lo is None) != (hi is None) or (lo is not None and
                (type(lo) is not int or type(hi) is not int or not 1900 <= lo <= hi <= 9999)):
            errors.append("scope: invalid model-year range")
        if not choice(scope["coverage"], {"complete", "partial", "unknown"}):
            errors.append("scope: invalid coverage")
    catalog = blueprint["catalog"]
    if fields(catalog, {"profile_version", "registry_version", "vss_release"}, "catalog"):
        if not isinstance(profile, dict) or not isinstance(profile.get("observations"), list):
            return sorted(errors + ["catalog: invalid semantic profile"])
        declared = (catalog["profile_version"], catalog["registry_version"], catalog["vss_release"])
        referenced = (profile.get("profile_version"), profile.get("runtime_registry_version"),
                      profile.get("vss_release"))
        if not all(nonempty(value) for value in declared + referenced):
            errors.append("catalog: revisions must be nonblank strings")
        elif declared != referenced:
            errors.append("catalog: referenced revision mismatch")
    if not isinstance(profile, dict) or not isinstance(profile.get("observations"), list):
        return sorted(errors + ["catalog: invalid semantic profile"])
    semantic = {r["key"]: r for r in profile["observations"] if isinstance(r, dict) and key(r.get("key"))}
    evidence = indexed(blueprint["evidence"], {"id", "kind", "reference", "version", "scope", "status"}, "evidence")
    for row_id, row in evidence.items():
        if (not choice(row["kind"], EVIDENCE_KINDS) or not choice(row["status"], STATUSES)
                or not all(nonempty(row[f]) for f in ("reference", "version", "scope"))):
            errors.append(f"evidence {row_id}: invalid provenance")
        if row["kind"] == "public_reference" and row["status"] in ("observed", "verified"):
            errors.append(f"evidence {row_id}: a reference cannot establish observation or verification")

    def evidence_ref(row, loc):
        ref = row["evidence_id"]
        state = row["status"]
        if not choice(state, STATUSES):
            errors.append(f"{loc}: invalid evidence status")
        if ref is None:
            if state != "unknown":
                errors.append(f"{loc}: evidence required")
            return
        if not key(ref) or ref not in evidence:
            errors.append(f"{loc}: unknown evidence reference")
            return
        if state != "unknown" and state != evidence[ref]["status"]:
            errors.append(f"{loc}: unsupported evidence promotion")

    components = indexed(blueprint["components"], {"id", "label", "role", "status", "evidence_id"}, "components")
    networks = indexed(blueprint["networks"], {"id", "label", "family", "status", "evidence_id"}, "networks")
    for row_id, row in components.items():
        if not nonempty(row["label"]) or not choice(row["role"], {"observation_source", "collector", "consumer", "other"}):
            errors.append(f"component {row_id}: invalid role or label")
        evidence_ref(row, f"component {row_id}")
    for row_id, row in networks.items():
        if not nonempty(row["label"]) or not choice(row["family"], {"can", "ethernet", "someip", "local", "unknown"}):
            errors.append(f"network {row_id}: invalid family or label")
        evidence_ref(row, f"network {row_id}")
    if set(components) & set(networks):
        errors.append("graph: component and network IDs overlap")
    relationships = indexed(blueprint["relationships"], {"id", "component_id", "network_id", "status", "evidence_id"}, "relationships")
    seen_edges = set()
    for row_id, row in relationships.items():
        a, b = row["component_id"], row["network_id"]
        if not key(a) or not key(b) or a not in components or b not in networks:
            errors.append(f"relationship {row_id}: dangling reference")
        elif (a, b) in seen_edges:
            errors.append(f"relationship {row_id}: duplicate logical relationship")
        else:
            seen_edges.add((a, b))
        evidence_ref(row, f"relationship {row_id}")
    capabilities = indexed(blueprint["capabilities"], {"id", "component_id", "semantic_key", "availability",
                                                       "status", "evidence_id"}, "capabilities")
    seen_capabilities = set()
    for row_id, row in capabilities.items():
        a, b = row["component_id"], row["semantic_key"]
        if not key(a) or a not in components:
            errors.append(f"capability {row_id}: unknown component")
        if not key(b) or b not in semantic:
            errors.append(f"capability {row_id}: unknown semantic key")
        if key(a) and key(b):
            if (a, b) in seen_capabilities:
                errors.append(f"capability {row_id}: duplicate component observation")
            seen_capabilities.add((a, b))
        if not choice(row["availability"], AVAILABILITY):
            errors.append(f"capability {row_id}: invalid availability")
        if row["status"] == "unknown" and row["availability"] != "unknown":
            errors.append(f"capability {row_id}: unknown evidence cannot establish availability")
        evidence_ref(row, f"capability {row_id}")
    return sorted(errors)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("blueprint", type=Path, nargs="+")
    parser.add_argument("--profile", type=Path, default=PROFILE)
    args = parser.parse_args()
    try:
        profile = read_json(args.profile)
        failed = False
        for path in args.blueprint:
            errors = validate(read_json(path), profile)
            if errors:
                failed = True
                print(f"{path.name}: invalid")
                for error in errors:
                    print(f"  {error}")
            else:
                print(f"{path.name}: valid synthetic blueprint")
        return int(failed)
    except (OSError, ValueError, TypeError) as error:
        parser.exit(1, f"invalid input: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
