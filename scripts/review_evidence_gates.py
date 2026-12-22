#!/usr/bin/env python3
"""Evaluate declared synthetic review records; never authorize deployment."""
import argparse
from datetime import date
import json
from pathlib import Path
import re

from package_audit_bundle import decode_json, fields, read_limited, verify, MAX_METADATA
import tarfile

GATES = tuple(f"G{i}" for i in range(1, 8))
SCOPE = "synthetic_offline_review"


def token(value):
    if not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.:@/-]{0,127}", value):
        raise ValueError("expected a bounded identifier")
    return value


def day(value):
    if not isinstance(value, str) or not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}", value):
        raise ValueError("expected date in YYYY-MM-DD form")
    return date.fromisoformat(value)


def index_gates(rows, label):
    if not isinstance(rows, list) or len(rows) > len(GATES):
        raise ValueError(f"invalid {label} list")
    indexed = {}
    for row in rows:
        if not isinstance(row, dict):
            raise ValueError(f"invalid {label} row")
        gate = row.get("gate")
        if not isinstance(gate, str) or gate not in GATES or gate in indexed:
            raise ValueError(f"invalid or duplicate {label} gate")
        indexed[gate] = row
    return indexed


def evaluate(manifest, document, as_of):
    fields(document, "scope generation_id reviews exceptions waivable_gates", "review document")
    if manifest["schema_version"] != 2 or document["scope"] != SCOPE or (
        document["generation_id"] != manifest["generation_id"]
    ):
        raise ValueError("review document must target the verified v2 generation and synthetic scope")
    waivable = document["waivable_gates"]
    if not isinstance(waivable, list) or len(waivable) > len(GATES) or any(
        not isinstance(gate, str) or gate not in GATES for gate in waivable
    ) or len(set(waivable)) != len(waivable):
        raise ValueError("invalid or duplicate waivable gate")
    reviews = index_gates(document["reviews"], "review")
    exceptions = index_gates(document["exceptions"], "exception")
    checks = {row["id"]: row for row in manifest["metadata"]["checks"]}
    attached = manifest["trace_index"]["gates"]
    for row in reviews.values():
        fields(row, "gate author reviewer reviewed_on outcome", "review")
        token(row["author"])
        token(row["reviewer"])
        day(row["reviewed_on"])
        if row["outcome"] not in ("pass", "blocked"):
            raise ValueError("review outcome must be pass or blocked")
    for row in exceptions.values():
        fields(row, "gate owner expires_on reason", "exception")
        token(row["owner"])
        day(row["expires_on"])
        reason = row["reason"]
        if not isinstance(reason, str) or not reason.strip() or len(reason) > 512:
            raise ValueError("exception requires a reason of at most 512 characters")
    results = {}
    for gate in GATES:
        review = reviews.get(gate)
        exception = exceptions.get(gate)
        linked = attached.get(gate, [])
        reason = None
        if not linked or any(checks[item]["status"] != "recorded" for item in linked):
            reason = "missing_or_unknown_evidence"
        elif not review:
            reason = "missing_review"
        elif review["author"].casefold() == review["reviewer"].casefold():
            reason = "reviewer_matches_author"
        elif day(review["reviewed_on"]) > as_of:
            reason = "future_review"
        elif review["outcome"] == "pass" and exception:
            reason = "unexpected_exception"
        elif review["outcome"] == "blocked":
            if not exception:
                reason = "blocked_review"
            elif gate not in waivable:
                reason = "nonwaivable_gate"
            elif day(exception["expires_on"]) <= as_of:
                reason = "expired_exception"
            elif exception["owner"].casefold() == review["reviewer"].casefold():
                reason = "reviewer_matches_exception_owner"
        results[gate] = {
            "state": "HOLD" if reason else ("EXCEPTION_RECORDED" if exception else "REVIEW_RECORDED"),
            "reason": reason,
        }
    return {
        "scope": SCOPE,
        "as_of": as_of.isoformat(),
        "generation_id": manifest["generation_id"],
        "bundle_review_status": "HOLD",
        "offline_review_state": (
            "HOLD" if any(row["state"] == "HOLD" for row in results.values()) else "RECORDS_COMPLETE"
        ),
        "deployment_authorized": False,
        "gates": results,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", required=True, type=Path)
    parser.add_argument("--reviews", required=True, type=Path)
    parser.add_argument("--expected-generation", required=True)
    parser.add_argument("--as-of", required=True)
    parser.add_argument("--previous", type=Path)
    args = parser.parse_args()
    try:
        if not re.fullmatch("[0-9a-f]{64}", args.expected_generation):
            raise ValueError("expected a lowercase hex generation ID")
        manifest = verify(args.bundle, args.previous, args.expected_generation)
        document = decode_json(read_limited(args.reviews, MAX_METADATA))
        report = evaluate(manifest, document, day(args.as_of))
    except (ValueError, OSError, EOFError, tarfile.TarError, RecursionError) as error:
        report = {
            "scope": SCOPE,
            "bundle_review_status": "HOLD",
            "offline_review_state": "HOLD",
            "deployment_authorized": False,
            "error": str(error),
        }
        print(json.dumps(report, sort_keys=True))
        return 2
    print(json.dumps(report, sort_keys=True))
    return int(report["offline_review_state"] == "HOLD")


if __name__ == "__main__":
    raise SystemExit(main())
