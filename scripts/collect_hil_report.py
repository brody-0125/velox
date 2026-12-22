#!/usr/bin/env python3
"""Inventory operator-supplied hardware evidence without granting a test verdict."""
import argparse
import copy
import hashlib
import json
from pathlib import Path

CHUNK = 1024 * 1024
MAX_FILE = 64 * 1024 * 1024

def fingerprint(path):
    if path.is_symlink() or not path.is_file():
        return None
    sha = hashlib.sha256()
    size = 0
    with path.open("rb") as f:
        while data := f.read(CHUNK):
            size += len(data)
            if size > MAX_FILE:
                raise ValueError("evidence file exceeds the local inventory cap")
            sha.update(data)
    return {"sha256": sha.hexdigest(), "bytes": size}

def collect(template, directory):
    if template.get("schema_version") != 1 or template.get("scope") != "external_evidence_template":
        raise ValueError("expected a versioned unexecuted template")
    report = copy.deepcopy(template)
    report["scope"] = "external_evidence_inventory"
    report["exit_gate"] = "HOLD"
    seen=set()
    for row in report.get("results", []):
        case=row["id"]
        if case in seen or row.get("status")!="NOT_RUN":
            raise ValueError("duplicate case or template contains an asserted verdict")
        seen.add(case)
        name = row["evidence_file"]
        if Path(name).name != name or name in ("", ".", ".."):
            raise ValueError("invalid evidence basename")
        observed=fingerprint(directory/name)
        row["evidence"] = observed
        row["status"] = "PROVIDED_UNREVIEWED" if observed else "NOT_PROVIDED"
    report["counts"] = {"listed": len(seen),
                        "provided_unreviewed": sum(r["status"]=="PROVIDED_UNREVIEWED" for r in report["results"])}
    # Do not use this computer's architecture, clock, or Git HEAD as provenance
    # of externally executed tests. The operator must supply and verify it.
    return report

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--template",type=Path,required=True)
    p.add_argument("--evidence-dir",type=Path,required=True)
    p.add_argument("--out",type=Path,required=True)
    args=p.parse_args()
    with args.template.open(encoding="utf-8") as f:
        report=collect(json.load(f),args.evidence_dir)
    with args.out.open("x",encoding="utf-8") as f:
        json.dump(report,f,indent=2)
        f.write("\n")
    # An inventory alone is never a successful HIL verdict.

if __name__=="__main__":
    main()
