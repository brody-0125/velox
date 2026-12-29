#!/usr/bin/env python3
"""Check independent, pinned signers for a specific offline image. Never deploy."""
import argparse
from datetime import date
import json
from pathlib import Path

from image_build import canonical
from image_evidence import read, strict, verify, verify_signature
from image_sbom import SHA256

ROLES = ("independent-reviewer", "release-authority")


def assess(bundle, digest, revision, issuer, records, pins, as_of):
    result = verify(bundle, digest, revision, issuer)
    if not set(pins) <= set(ROLES) or any(not SHA256.fullmatch(pin) for pin in pins.values()):
        raise ValueError("invalid trust policy")
    if len({issuer, *pins.values()}) != 1 + len(pins):
        raise ValueError("separate signing identities required")
    decisions = {}
    previous = None
    for role in ROLES:
        message = records / (role + ".json")
        if role not in pins or not message.is_file():
            decisions[role] = "MISSING"
            continue
        verify_signature(records / (role + ".pem"), pins[role], message, records / (role + ".sig"))
        raw = read(message, 4096)
        record = strict(raw)
        issued, expiry = (date.fromisoformat(record[field]) for field in ("issued_on", "expires_on"))
        expected = {"scope": result["scope"], "role": role, "issued_on": issued.isoformat(),
                    "expires_on": expiry.isoformat(), "statement_sha256": result["statement_sha256"],
                    "decision": record["decision"]}
        if (raw != canonical(expected) or record["decision"] not in ("accept", "hold")
                or not issued <= as_of < expiry or (previous and issued < previous)):
            raise ValueError("invalid decision, generation or validity period")
        previous = issued
        decisions[role] = record["decision"].upper()
    result["signed_decisions"] = decisions
    result["offline_review"] = ("RECORDS_COMPLETE" if all(v == "ACCEPT" for v in decisions.values()) else "HOLD")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", required=True, type=Path)
    parser.add_argument("--records", required=True, type=Path)
    parser.add_argument("--image-sha256", required=True)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--expected-key-sha256", required=True)
    parser.add_argument("--as-of", required=True, type=date.fromisoformat)
    for role in ROLES:
        parser.add_argument(f"--{role}-sha256")
    args = parser.parse_args()
    pins = {role: vars(args)[role.replace("-", "_") + "_sha256"] for role in ROLES}
    result = assess(args.directory, args.image_sha256, args.revision, args.expected_key_sha256,
                    args.records, {k: v for k, v in pins.items() if v}, args.as_of)
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
