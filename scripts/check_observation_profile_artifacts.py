#!/usr/bin/env python3
"""Verify independently normalized, committed runtime inventory and drift controls."""

import argparse
import copy
import json
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from validate_observation_profile import PROFILE

VALIDATOR = Path(__file__).with_name("validate_observation_profile.py")


def check(profile, registry, projection, expected_error=None):
    result = subprocess.run(
        [sys.executable, str(VALIDATOR), "--profile", str(profile),
         "--registry-json", str(registry), "--projection-json", str(projection)],
        capture_output=True, text=True, check=False,
    )
    if expected_error is None:
        if result.returncode != 0:
            raise ValueError(f"committed inventory check failed: {result.stderr.strip()}")
        print(result.stdout.strip())
    elif result.returncode != 1 or expected_error not in result.stderr.splitlines():
        raise ValueError(f"drift control did not fail as expected: {expected_error}")
    else:
        print(f"expected rejection: {expected_error}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--profile", type=Path, default=PROFILE)
    parser.add_argument("--registry-json", type=Path, required=True)
    parser.add_argument("--projection-json", type=Path, required=True)
    args = parser.parse_args()
    try:
        check(args.profile, args.registry_json, args.projection_json)
        profile = json.loads(args.profile.read_text(encoding="utf-8"))
        with TemporaryDirectory(prefix="velox-profile-drift-") as directory:
            changed_profile = Path(directory) / "profile.json"
            version_drift = copy.deepcopy(profile)
            version_drift["runtime_registry_version"] = (
                "0.0" if profile["runtime_registry_version"] != "0.0" else "0.1"
            )
            changed_profile.write_text(json.dumps(version_drift), encoding="utf-8")
            check(changed_profile, args.registry_json, args.projection_json, "registry version mismatch")

            unit_drift = copy.deepcopy(profile)
            row = next(row for row in unit_drift["observations"]
                       if row["source"]["kind"] == "local_registry")
            row["unit"] += "_fixture_drift"
            changed_profile.write_text(json.dumps(unit_drift), encoding="utf-8")
            check(changed_profile, args.registry_json, args.projection_json,
                  "registry inventory/type/unit mismatch")

            projection_drift = json.loads(args.projection_json.read_text(encoding="utf-8"))
            projection_drift["mappings"] = []
            if not profile["runtime_projection_count"]:
                projection_drift["mappings"] = [{}]
            changed_projection = Path(directory) / "projection.json"
            changed_projection.write_text(json.dumps(projection_drift), encoding="utf-8")
            check(args.profile, args.registry_json, changed_projection, "projection count mismatch")
    except (OSError, ValueError, StopIteration) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
