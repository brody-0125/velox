#!/usr/bin/env python3
"""Generate isolated, synthetic blueprint evidence and an exact input receipt."""
import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

from compare_blueprints import compare, to_markdown
from render_blueprint import render
from validate_blueprint import PROFILE, ROOT, read_json, validate

SCRIPT_NAMES = ("validate_blueprint.py", "render_blueprint.py", "compare_blueprints.py",
                "collect_blueprint_evidence.py")


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def load_with_digest(path):
    digest = sha256(path)
    data = read_json(path)
    if sha256(path) != digest:
        raise ValueError(f"input changed while reading: {path.name}")
    return data, {"filename": path.name, "sha256": digest}


def checkout_identity(require_checkout):
    # A partial source snapshot is useful locally but is not a verified Git revision.
    expected = os.environ.get("GITHUB_SHA")
    result = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "--show-toplevel", "HEAD"],
                            capture_output=True, text=True, check=False)
    values = result.stdout.splitlines()
    if (result.returncode != 0 or len(values) != 2 or Path(values[0]).resolve() != ROOT.resolve()
            or re.fullmatch(r"[0-9a-f]{40}", values[1]) is None):
        if require_checkout:
            raise ValueError("exact repository checkout not available")
        return {"status": "NOT_RUN", "reason": "no verified repository checkout", "sha": None}
    actual = values[1]
    if expected and expected != actual:
        raise ValueError("checkout does not match GITHUB_SHA")
    dirty = subprocess.run(["git", "-C", str(ROOT), "status", "--porcelain", "--untracked-files=no"],
                           capture_output=True, text=True, check=True).stdout
    if dirty and require_checkout:
        raise ValueError("tracked files differ from exact checkout")
    return {"status": "PASS" if not dirty else "NOT_RUN", "sha": actual,
            "reason": "verified tracked checkout" if not dirty else "tracked files modified",
            "expected_event_sha": expected}


def collect(current, profile, output, baseline=None, baseline_profile=None, require_checkout=False):
    current_doc, current_meta = load_with_digest(current)
    current_profile, profile_meta = load_with_digest(profile)
    errors = validate(current_doc, current_profile)
    if errors:
        raise ValueError("current validation failed: " + "; ".join(errors))

    checkout = checkout_identity(require_checkout)
    svg, page = render(current_doc, current_profile)
    artifacts = {"blueprint.svg": svg, "blueprint.html": page}
    receipt = {
        "schema_version": "1.0",
        "scope": "synthetic_declarations_only",
        "checkout": checkout,
        "python_version": sys.version.split()[0],
        "tools": {name: sha256(ROOT / "scripts" / name) for name in SCRIPT_NAMES},
        "current": {**current_meta, "profile": profile_meta, "profile_id": current_doc["profile_id"],
                    "revision": current_doc["revision"], "catalog": current_doc["catalog"],
                    "evidence": sorted(current_doc["evidence"], key=lambda item: item["id"])},
        "validation": {"status": "PASS"},
        "comparison": {"status": "NOT_RUN", "reason": "no explicit baseline supplied"},
    }
    if baseline is not None:
        before_doc, before_meta = load_with_digest(baseline)
        before_profile_doc, before_profile_meta = load_with_digest(baseline_profile or profile)
        diff = compare(before_doc, current_doc, before_profile_doc, current_profile)
        receipt["baseline"] = {**before_meta, "profile": before_profile_meta,
                               "profile_id": before_doc["profile_id"], "revision": before_doc["revision"],
                               "catalog": before_doc["catalog"],
                               "evidence": sorted(before_doc["evidence"], key=lambda item: item["id"])}
        comparable = diff["comparison"]["comparable_presence"]
        receipt["comparison"] = {
            "status": "PASS" if comparable else "NOT_COMPARABLE",
            "reason": diff["comparison"]["reason"],
            "change_counts": dict(sorted(Counter(row["change"] for row in diff["changes"]).items())),
        }
        artifacts["comparison.json"] = json.dumps(diff, indent=2, sort_keys=True, ensure_ascii=False) + "\n"
        artifacts["comparison.md"] = to_markdown(diff)
    else:
        artifacts["comparison.md"] = "# Blueprint revision comparison\n\nNOT_RUN: no explicit baseline supplied.\n"

    # Input and checkout validation precede all writes; the destination must be fresh.
    output.mkdir(parents=True, exist_ok=False)
    for name, content in artifacts.items():
        (output / name).write_text(content, encoding="utf-8")
    receipt["artifacts"] = {name: sha256(output / name) for name in sorted(artifacts)}
    (output / "receipt.json").write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("current", type=Path)
    parser.add_argument("--profile", type=Path, default=PROFILE)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--baseline-profile", type=Path)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--require-checkout", action="store_true")
    args = parser.parse_args()
    if args.baseline_profile and not args.baseline:
        parser.error("--baseline-profile requires --baseline")
    try:
        receipt = collect(args.current, args.profile, args.output_dir, args.baseline,
                          args.baseline_profile, args.require_checkout)
    except (OSError, ValueError, TypeError, subprocess.CalledProcessError) as error:
        parser.exit(1, f"blueprint evidence failed: {error}\n")
    print(f"Blueprint validation {receipt['validation']['status']}; comparison {receipt['comparison']['status']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
