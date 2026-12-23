#!/usr/bin/env python3
"""Validate the offline capability profile and an optional normalized registry."""
import argparse
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROFILE = ROOT / "canonical_model" / "observation-profile.v1.json"
DOMAINS = {"trip_motion", "energy", "maintenance", "environment", "platform", "quality"}
POLICY = {"cabin_occupant_details", "precise_location_and_identity", "safety_function_and_control_data"}
TYPES = {"float32", "float64", "int32", "int64", "uint8", "uint32", "uint64", "bool", "enum"}
ROW_KEYS = {"key", "domain", "applicability", "value_type", "unit", "source", "implementation",
            "verification", "vehicle_availability"}
ROOT_KEYS = {"profile_version", "vss_release", "source_mode", "runtime_registry_version",
             "runtime_projection_count", "domains", "policy_review_domains", "observations"}


def validate(profile, registry=None, projection=None):
    """Return sorted diagnostic messages; do not infer source availability."""
    if not isinstance(profile, dict) or set(profile) != ROOT_KEYS:
        return ["invalid profile fields"]
    errors = []
    if (profile["profile_version"], profile["vss_release"], profile["source_mode"]) != (
            "1.0", "4.2", "offline_observation_only"):
        errors.append("unsupported profile version or mode")
    version = profile["runtime_registry_version"]
    if not isinstance(version, str) or not re.fullmatch(r"\d+\.\d+", version):
        errors.append("invalid registry version")
    count = profile["runtime_projection_count"]
    if type(count) is not int or count < 0:
        errors.append("invalid projection count")
    for field, expected in (("domains", DOMAINS), ("policy_review_domains", POLICY)):
        values = profile[field]
        if not isinstance(values, list) or not all(isinstance(v, str) for v in values) or \
                set(values) != expected or len(values) != len(expected):
            errors.append(f"invalid {field}")
    rows = profile["observations"]
    if not isinstance(rows, list) or not rows:
        return sorted(errors + ["observations must be a nonempty list"])
    seen, covered, existing = set(), set(), {}
    for row in rows:
        if not isinstance(row, dict) or set(row) != ROW_KEYS:
            errors.append("invalid observation fields")
            continue
        key = row["key"]
        if not isinstance(key, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", key):
            errors.append("invalid observation key")
            continue
        if key in seen:
            errors.append(f"{key}: duplicate")
        seen.add(key)
        domain, app, typ, unit = (row[k] for k in ("domain", "applicability", "value_type", "unit"))
        if not isinstance(domain, str) or domain not in DOMAINS:
            errors.append(f"{key}: invalid domain")
        else:
            covered.add(domain)
        if app not in ("common", "conditional", "platform") or not isinstance(typ, str) or typ not in TYPES:
            errors.append(f"{key}: invalid applicability or type")
        if not isinstance(unit, str) or not unit.strip():
            errors.append(f"{key}: missing unit")
        impl, verified, available = (row[k] for k in ("implementation", "verification", "vehicle_availability"))
        source = row["source"]
        if not isinstance(source, dict):
            errors.append(f"{key}: invalid source")
            continue
        kind, ref = source.get("kind"), source.get("reference")
        if kind == "local_registry":
            if set(source) != {"kind", "reference"} or ref != "canonical_model/signals.yaml" or \
               (impl, verified, available) != ("numeric_v1", "offline_lab", "unknown") or app == "platform":
                errors.append(f"{key}: inconsistent local evidence")
            existing[key] = (typ, unit)
        elif kind == "vss_4_2":
            term = source.get("term")
            if set(source) != {"kind", "reference", "term"} or not isinstance(ref, str) or \
               not re.fullmatch(r"spec/[A-Za-z0-9_/]+\.vspec", ref) or not isinstance(term, str) or \
               not re.fullmatch(r"[A-Za-z][A-Za-z0-9.]*", term) or app == "platform" or \
               (impl, verified, available) != ("not_implemented", "not_run", "unknown"):
                errors.append(f"{key}: inconsistent VSS evidence")
        elif kind == "velox_profile":
            if set(source) != {"kind", "reference"} or ref != "docs/sdv-observation-profile.md" or \
               app != "platform" or domain not in ("platform", "quality") or \
               (impl, verified, available) != ("not_implemented", "not_run", "not_applicable"):
                errors.append(f"{key}: inconsistent platform evidence")
        else:
            errors.append(f"{key}: unrecognized source")
    if covered != DOMAINS:
        errors.append("missing domain coverage")
    if type(count) is int and count > len(existing):
        errors.append("projection count exceeds existing observations")
    if registry is not None:
        if not isinstance(registry, dict) or registry.get("signal_registry_version") != version:
            errors.append("registry version mismatch")
        else:
            actual = {}
            signals = registry.get("signals")
            if not isinstance(signals, list):
                return sorted(errors + ["invalid registry signals"])
            for s in signals:
                if not isinstance(s, dict) or not isinstance(s.get("canon_signal"), str):
                    errors.append("invalid registry entry")
                    continue
                name = s["canon_signal"]
                if name in actual:
                    errors.append(f"{name}: duplicate registry entry")
                actual[name] = (s.get("value_type"), s.get("unit"))
            if actual != existing:
                errors.append("registry inventory/type/unit mismatch")
    if projection is not None:
        if not isinstance(projection, dict) or projection.get("signal_registry_version") != version or \
                projection.get("vss_release") != profile["vss_release"]:
            errors.append("projection version mismatch")
        else:
            mappings = projection.get("mappings")
            if not isinstance(mappings, list) or len(mappings) != count:
                errors.append("projection count mismatch")
            else:
                names = [m.get("canon_signal") for m in mappings if isinstance(m, dict)]
                if len(names) != count or not all(isinstance(n, str) and n in existing for n in names) or \
                        len(set(names)) != len(names):
                    errors.append("projection inventory mismatch")
    return sorted(errors)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", type=Path, default=PROFILE)
    parser.add_argument("--registry-json", type=Path)
    parser.add_argument("--projection-json", type=Path)
    args = parser.parse_args()
    try:
        profile = json.loads(args.profile.read_text(encoding="utf-8"))
        registry = json.loads(args.registry_json.read_text(encoding="utf-8")) if args.registry_json else None
        projection = json.loads(args.projection_json.read_text(encoding="utf-8")) if args.projection_json else None
        if args.registry_json and registry is None:
            raise ValueError("registry JSON must not be null")
        if args.projection_json and projection is None:
            raise ValueError("projection JSON must not be null")
        errors = validate(profile, registry, projection)
    except (OSError, ValueError, TypeError) as error:
        parser.exit(1, f"invalid input: {error}\n")
    if errors:
        parser.exit(1, "\n".join(errors) + "\n")
    print(f"valid static profile: {len(profile['observations'])} observations; "
          f"registry comparison {'performed' if registry is not None else 'not requested'}; "
          f"projection comparison {'performed' if projection is not None else 'not requested'}")


if __name__ == "__main__":
    main()
