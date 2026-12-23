#!/usr/bin/env python3
"""Validate generic, synthetic v2 observations without using v1 replay."""
import argparse
import json
import math
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCHEMA = ROOT / "contracts" / "typed-observation-lab.v2.json"
FIXTURE = ROOT / "examples" / "typed-observations.v2.jsonl"
VERSION = "2.0"
FIELDS = {"schema_version", "key", "state", "value"}
NON_PRESENT = ("missing", "invalid", "stale", "unsupported")
INT_RANGES = {"uint64": (0, (1 << 64) - 1), "int64": (-(1 << 63), (1 << 63) - 1)}
TYPES = {"bool", "enum", "float64", *INT_RANGES}


def _pairs(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key: {key}")
        result[key] = value
    return result


def _nonfinite(value):
    raise ValueError(f"non-finite JSON constant: {value}")


def decode(text):
    return json.loads(text, object_pairs_hook=_pairs, parse_constant=_nonfinite)


def finite_number(value):
    if type(value) is int:
        return abs(value) <= (1 << 53) - 1
    return type(value) is float and math.isfinite(value)


def validate_schema(schema):
    if not isinstance(schema, dict) or set(schema) != {"schema_version", "mode", "observations"} or \
            schema["schema_version"] != VERSION or schema["mode"] != "offline_synthetic_only":
        raise ValueError("invalid fixture schema version, mode or fields")
    entries = schema["observations"]
    if not isinstance(entries, dict) or not entries:
        raise ValueError("fixture schema must declare observations")
    for key, spec in entries.items():
        if not isinstance(key, str) or not re.fullmatch(r"fixture_[a-z0-9_]+", key) or not isinstance(spec, dict):
            raise ValueError("invalid fixture observation declaration")
        typ, unit = spec.get("value_type"), spec.get("unit")
        if not isinstance(typ, str) or typ not in TYPES or not isinstance(unit, str) or not unit.strip():
            raise ValueError(f"{key}: invalid type or unit")
        required = {"value_type", "unit"}
        if typ == "enum":
            required.add("allowed_values")
            allowed = spec.get("allowed_values")
            if not isinstance(allowed, list) or not allowed or not all(
                    isinstance(item, str) and item for item in allowed) or len(set(allowed)) != len(allowed):
                raise ValueError(f"{key}: invalid enum values")
        if typ == "float64" and "valid_range" in spec:
            required.add("valid_range")
            bounds = spec["valid_range"]
            if not isinstance(bounds, list) or len(bounds) != 2 or not all(
                    finite_number(n) for n in bounds) or bounds[0] > bounds[1]:
                raise ValueError(f"{key}: invalid range")
        if set(spec) != required:
            raise ValueError(f"{key}: unexpected declaration fields")
    return entries


def validate_record(record, entries):
    """Return the same record after strict type/presence validation."""
    if not isinstance(record, dict) or set(record) != FIELDS or record["schema_version"] != VERSION:
        raise ValueError("invalid observation version or fields")
    key, state, value = record["key"], record["state"], record["value"]
    if not isinstance(key, str) or key not in entries:
        raise ValueError("unknown fixture observation key")
    if state in NON_PRESENT:
        if value is not None:
            raise ValueError(f"{key}: non-present state requires null")
        return record
    if state != "present" or value is None:
        raise ValueError(f"{key}: expected present value or explicit non-present state")
    spec = entries[key]
    typ = spec["value_type"]
    if typ == "bool":
        valid = type(value) is bool
    elif typ == "enum":
        valid = isinstance(value, str) and value in spec["allowed_values"]
    elif typ in INT_RANGES:
        valid = isinstance(value, str) and len(value) <= 20 and bool(
            re.fullmatch(r"(?:0|-?[1-9][0-9]*)", value))
        if valid:
            low, high = INT_RANGES[typ]
            valid = low <= int(value) <= high
    elif typ == "float64":
        valid = finite_number(value)
        if valid and "valid_range" in spec:
            low, high = spec["valid_range"]
            valid = low <= value <= high
    else:
        valid = False
    if not valid:
        raise ValueError(f"{key}: invalid {typ} value")
    return record


def encode(record, entries):
    validate_record(record, entries)
    return json.dumps(record, allow_nan=False, sort_keys=True, separators=(",", ":"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--schema", type=Path, default=SCHEMA)
    parser.add_argument("--input", type=Path, default=FIXTURE)
    args = parser.parse_args()
    try:
        entries = validate_schema(decode(args.schema.read_text(encoding="utf-8")))
        count = 0
        with args.input.open(encoding="utf-8") as lines:
            for number, line in enumerate(lines, 1):
                try:
                    record = validate_record(decode(line), entries)
                    if decode(encode(record, entries)) != record:
                        raise ValueError("roundtrip mismatch")
                except ValueError as error:
                    raise ValueError(f"line {number}: {error}") from error
                count += 1
        if not count:
            raise ValueError("empty fixture")
    except (OSError, ValueError, TypeError) as error:
        parser.exit(1, f"{error}\n")
    print(f"validated {count} synthetic v2 records with exact roundtrip")


if __name__ == "__main__":
    main()
