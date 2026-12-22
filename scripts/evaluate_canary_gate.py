#!/usr/bin/env python3
"""Evaluate an offline canary-evidence fixture; never change a rollout or release."""
import argparse
import json
import math
from pathlib import Path

COUNT_FIELDS = ("observed_units", "crashed_units", "received_frames", "dropped_frames", "window_seconds")
THRESHOLD_FIELDS = ("min_units", "min_frames", "min_window_seconds", "max_crash_rate", "max_drop_rate")

def count(x):
    return type(x) is int and x >= 0

def ratio(x):
    return type(x) in (int, float) and math.isfinite(x) and 0 <= x <= 1

def evaluate(matrix, requested_ring=None):
    result = {"decision": "HOLD", "ring_id": requested_ring, "matrix_updated": False,
              "scope": "offline_evidence_only", "reasons": []}
    if not isinstance(matrix, dict) or matrix.get("schema_version") != 1 or matrix.get("evidence_mode") != "SYNTHETIC":
        result["reasons"] = ["unsupported_or_missing_evidence_mode"]
        return result
    rings = matrix.get("rings")
    if not isinstance(rings, list) or not all(isinstance(r, dict) for r in rings):
        result["reasons"] = ["invalid_rings"]
        return result
    ids = [r.get("ring_id") for r in rings]
    if any(not isinstance(i, str) or not i for i in ids) or len(set(ids)) != len(ids):
        result["reasons"] = ["invalid_or_duplicate_ring"]
        return result
    active = [r for r in rings if r.get("status") == "EVALUATING"]
    if len(active) != 1 or (requested_ring is not None and active[0]["ring_id"] != requested_ring):
        result["reasons"] = ["ambiguous_or_inactive_ring"]
        return result
    r = active[0]
    result["ring_id"] = r["ring_id"]
    m, t = r.get("metrics"), r.get("thresholds")
    if not isinstance(m, dict) or not isinstance(t, dict):
        result["reasons"] = ["missing_metrics_or_thresholds"]
        return result
    if not all(count(m.get(k)) for k in COUNT_FIELDS) or not all(count(t.get(k)) and t[k] > 0 for k in THRESHOLD_FIELDS[:3]) or not all(ratio(t.get(k)) for k in THRESHOLD_FIELDS[3:]):
        result["reasons"] = ["missing_or_invalid_measurement"]
        return result
    if m["crashed_units"] > m["observed_units"]:
        result["reasons"] = ["inconsistent_unit_counts"]
        return result
    total = m["received_frames"] + m["dropped_frames"]
    if m["observed_units"] == 0 or total == 0 or m["window_seconds"] == 0:
        result["reasons"] = ["no_observed_denominator"]
        return result
    crash = m["crashed_units"] / m["observed_units"]
    drop = m["dropped_frames"] / total
    result.update(crash_rate=crash, drop_rate=drop, observed_units=m["observed_units"], attempted_frames=total)
    if crash > t["max_crash_rate"]:
        result["decision"] = "ABORT_REVIEW"
        result["reasons"] = ["crash_rate_exceeds_limit"]
    elif drop > t["max_drop_rate"]:
        result["reasons"] = ["drop_rate_exceeds_limit"]
    elif m["observed_units"] < t["min_units"] or total < t["min_frames"] or m["window_seconds"] < t["min_window_seconds"]:
        result["reasons"] = ["insufficient_observation"]
    else:
        result["decision"] = "ELIGIBLE_FOR_REVIEW"
        result["reasons"] = ["synthetic_thresholds_satisfied"]
    return result

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--matrix", type=Path, required=True)
    p.add_argument("--ring")
    p.add_argument("--out", type=Path, required=True)
    args = p.parse_args()
    if args.matrix.resolve() == args.out.resolve():
        p.error("output must differ from input")
    with args.matrix.open(encoding="utf-8") as f:
        matrix = json.load(f)
    result = evaluate(matrix, args.ring)
    with args.out.open("x", encoding="utf-8") as f:
        json.dump(result, f, indent=2, allow_nan=False)
        f.write("\n")
    return 0 if result["decision"] == "ELIGIBLE_FOR_REVIEW" else 1

if __name__ == "__main__":
    raise SystemExit(main())
