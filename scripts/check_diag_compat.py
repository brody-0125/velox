"""Check versioned local diagnostic JSONL contracts without qualifying a deployment."""

import argparse
import json
import math
import sys
from pathlib import Path


def reject_duplicate_keys(pairs):
    obj = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError("Duplicate JSON object key")
        obj[key] = value
    return obj


def invalid_constant(_):
    raise ValueError("Nonstandard JSON number")


def parse(text):
    return json.loads(text, object_pairs_hook=reject_duplicate_keys, parse_constant=invalid_constant)


def uint(value, bits):
    return type(value) is int and 0 <= value < (1 << bits)


FIELD_TYPES = {
    "string": lambda v: isinstance(v, str) and bool(v),
    "bool": lambda v: type(v) is bool,
    "u32_nonzero": lambda v: uint(v, 32) and v > 0,
    "u64": lambda v: uint(v, 64),
    "number_or_null": lambda v: (
        v is None or type(v) is int or type(v) is float and math.isfinite(v)
    ),
    "canonical_observation": lambda v: v == "canonical_observation",
    "listen_only": lambda v: v == "listen_only",
    "quality": lambda v: v in ("OK", "STALE", "INVALID"),
}
KEYS = {
    "manifest_version", "interface", "version", "provider", "consumer",
    "timing", "grade", "required_fields", "optional_fields",
}


def version(manifest):
    return manifest["version"]["major"], manifest["version"]["minor"]


def validate_manifest(m):
    if not isinstance(m, dict) or m.keys() != KEYS or type(m["manifest_version"]) is not int or m["manifest_version"] != 1:
        raise ValueError("Expected a complete manifest_version 1 object")
    if (m["interface"], m["provider"], m["consumer"]) != (
        "velox.local_diag.canonical_observation", "local_diag_cli", "check_diag_compat",
    ):
        raise ValueError("Manifest is not for the local diagnostic JSONL interface and reader")
    v = m["version"]
    if not isinstance(v, dict) or v.keys() != {"major", "minor"} or not all(
        uint(x, 32) for x in v.values()
    ) or v["major"] == 0:
        raise ValueError("Expected a positive major and a nonnegative minor version")
    timing = m["timing"]
    if not isinstance(timing, dict) or timing.keys() != {"clock", "delivery_deadline"} or not all(
        FIELD_TYPES["string"](x) for x in (*timing.values(), m["grade"])
    ):
        raise ValueError("Declare the timing clock, delivery deadline and grade")
    for group in ("required_fields", "optional_fields"):
        fields = m[group]
        if not isinstance(fields, dict) or not all(
            name.isidentifier() and isinstance(kind, str) and kind in FIELD_TYPES
            for name, kind in fields.items()
        ):
            raise ValueError(f"Invalid {group} declaration")
    required = m["required_fields"]
    if required.keys() & m["optional_fields"].keys():
        raise ValueError("Required and optional fields must be disjoint")
    if any(required.get(name) != kind for name, kind in {
        "kind": "canonical_observation", "transport_mode": "listen_only",
        "signal_quality": "quality", "value": "number_or_null",
    }.items()):
        raise ValueError("The local reader requires observation kind, quality, value and listen-only mode")
    return m


def compare(baseline, candidate):
    baseline, candidate = validate_manifest(baseline), validate_manifest(candidate)
    old_major, old_minor = version(baseline)
    new_major, new_minor = version(candidate)
    old_optional, new_optional = baseline["optional_fields"], candidate["optional_fields"]
    evidence = [key for key in ("timing", "grade") if baseline[key] != candidate[key]]
    problems = []
    if old_major != new_major:
        problems.append("major_version_mismatch")
    elif new_minor < old_minor:
        problems.append("minor_version_regressed")
    else:
        if baseline["required_fields"] != candidate["required_fields"]:
            problems.append("required_fields_changed")
        if any(new_optional.get(key) != val for key, val in old_optional.items()):
            problems.append("existing_optional_field_changed")
        if (old_optional != new_optional or evidence) and new_minor == old_minor:
            problems.append("minor_version_not_incremented")
    return {
        "schema_compatible": not problems,
        "schema_issues": problems,
        "requires_external_evidence_for": evidence,
        "consumer_qualified": False,
    }


def check_record(record, provider, reader):
    if not isinstance(record, dict):
        raise ValueError("Expected a JSON object")
    required = provider["required_fields"]
    declared = required | provider["optional_fields"]
    if not required.keys() <= record.keys() <= declared.keys():
        raise ValueError("Record has missing required fields or undeclared provider fields")
    if any(not FIELD_TYPES[declared[name]](value) for name, value in record.items()):
        raise ValueError("Record field does not match its declared type")
    if (record["signal_quality"] == "OK") == (record["value"] is None):
        raise ValueError("Only OK observations can contain a value")
    known = reader["required_fields"].keys() | reader["optional_fields"].keys()
    return {name: val for name, val in record.items() if name in known}


def validate_jsonl(path, provider, reader):
    count = 0
    with path.open(encoding="utf-8") as stream:
        for number, line in enumerate(stream, 1):
            if line.strip():
                try:
                    check_record(parse(line), provider, reader)
                except ValueError as error:
                    raise ValueError(f"Invalid observation at line {number}: {error}") from error
                count += 1
    if count == 0:
        raise ValueError("Expected at least one observation")
    return count


def load(path):
    return validate_manifest(parse(path.read_text(encoding="utf-8")))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    commands = p.add_subparsers(dest="command", required=True)
    compare_cmd = commands.add_parser("compare")
    compare_cmd.add_argument("baseline", type=Path)
    compare_cmd.add_argument("candidate", type=Path)
    read_cmd = commands.add_parser("read")
    read_cmd.add_argument("provider", type=Path)
    read_cmd.add_argument("reader", type=Path)
    read_cmd.add_argument("jsonl", type=Path)
    args = p.parse_args()
    try:
        if args.command == "compare":
            result = compare(load(args.baseline), load(args.candidate))
        else:
            provider, reader = load(args.provider), load(args.reader)
            older, newer = sorted((provider, reader), key=version)
            result = compare(older, newer)
            if result["schema_compatible"] and not result["requires_external_evidence_for"]:
                result["records_read"] = validate_jsonl(args.jsonl, provider, reader)
        print(json.dumps(result, indent=2))
        if not result["schema_compatible"]:
            return 2
        if result["requires_external_evidence_for"]:
            return 3
        return 0
    except (OSError, ValueError) as error:
        print(error, file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
