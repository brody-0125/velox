"""Render a local runtime review matrix without making a qualification claim."""

import argparse
import json
from pathlib import Path
import re
import subprocess
import sys

SHA = re.compile(r"[0-9a-f]{40}")
REFERENCE = re.compile(r"VELOX-REQ-[0-9]{3}")
STAGES = {
    "smoke": ("synthetic_canary",),
    "refresh": ("synthetic_canary", "lockfile_inventory", "rustsec"),
    "full": ("synthetic_canary", "lockfile_inventory", "rustsec", "benchmarks"),
}
CHECKS = {
    "VELOX-EV-001": ("synthetic_canary", {"PASS": "PASS"}),
    "VELOX-EV-002": ("lockfile_inventory", {"COLLECTED": "PASS"}),
    "VELOX-EV-003": ("rustsec", {"NO_FINDINGS": "PASS", "FINDINGS": "EXTERNAL_REVIEW"}),
    "VELOX-EV-004": ("benchmarks", {"MEASURED": "PARTIAL"}),
    "VELOX-EV-005": ("hil", {}),
    "VELOX-EV-006": ("sbom", {}),
}
OUTCOMES = {
    "PASS": "implemented",
    "PARTIAL": "partially_covered",
    "ERROR": "unverified",
    "BLOCKED": "unverified",
    "PENDING": "unverified",
    "SKIPPED": "unverified",
    "NOT_SUPPORTED": "unverified",
    "EXTERNAL_REVIEW": "external_review_required",
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def nonempty(value):
    return isinstance(value, str) and bool(value.strip())


def checked_revision(root, sha):
    require(isinstance(sha, str) and SHA.fullmatch(sha), "Expected full revision")
    head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=root, capture_output=True,
                          text=True, check=True, timeout=10).stdout.strip()
    require(head == sha, "Expected revision does not match checked-out source")


def load(path):
    require(path.stat().st_size <= 256 * 1024, "JSON input exceeds the size cap")

    def unique(pairs):
        data = {}
        for key, value in pairs:
            require(key not in data, "Duplicate JSON key")
            data[key] = value
        return data

    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique)


def committed_reference(root, sha, path):
    require(nonempty(path), "Missing implementation reference")
    p = Path(path)
    require(not p.is_absolute() and ".." not in p.parts and "\\" not in path
            and p.as_posix() == path and not path.startswith("-"), "Invalid relative reference")
    result = subprocess.run(["git", "cat-file", "-t", f"{sha}:{path}"], cwd=root,
                            capture_output=True, text=True, timeout=10)
    require(result.returncode == 0 and result.stdout.strip() == "blob",
            f"Reference not present at revision: {path}")


def index_inventory(inventory, root, sha):
    require(inventory.get("schema_version") == 1, "Unsupported inventory schema")
    require(inventory.get("scope") == "public-safe synthetic replay only", "Unexpected inventory scope")
    rows = inventory.get("rows")
    require(isinstance(rows, list) and rows, "Empty inventory")
    indexed = {}
    for row in rows:
        require(isinstance(row, dict) and set(row) == {
            "id", "scope", "source_material", "summary", "implementation_refs",
            "verification_method", "evidence_ref", "rationale",
        }, "Invalid inventory row")
        key = row["id"]
        require(isinstance(key, str) and REFERENCE.fullmatch(key) and key not in indexed,
                "Invalid or duplicate requirement identifier")
        require(all(nonempty(row[k]) for k in ("summary", "verification_method", "rationale")),
                f"Missing requirement description: {key}")
        refs = row["implementation_refs"]
        evidence = row["evidence_ref"]
        require(isinstance(refs, list) and all(nonempty(x) for x in refs)
                and len(set(refs)) == len(refs), f"Invalid implementation references: {key}")
        for ref in refs:
            committed_reference(root, sha, ref)
        if row["scope"] == "local_runtime":
            require(row["source_material"] == "available" and refs and evidence in CHECKS,
                    f"Missing local trace references: {key}")
        elif row["scope"] == "external_review":
            require(row["source_material"] in {"available", "unavailable"}
                    and (evidence is None or evidence in {"VELOX-EV-005", "VELOX-EV-006"}),
                    f"Invalid external references: {key}")
            require(row["source_material"] != "unavailable" or evidence is None,
                    f"Unavailable source cannot map to a check: {key}")
        elif row["scope"] == "outside_runtime":
            require(row["source_material"] == "available" and not refs and evidence is None,
                    f"Out-of-scope row cannot claim verification: {key}")
        else:
            raise ValueError(f"Unexpected scope: {key}")
        indexed[key] = row
    return indexed


def index_evidence(report, sha, root):
    require(report.get("scope") == "public-safe synthetic replay only"
            and report.get("release_decision") == "HOLD", "Unexpected evidence scope")
    checkout = report.get("checkout", {})
    require(checkout.get("status") == "PASS" and checkout.get("sha") == sha,
            "Evidence checkout not verified against expected revision")
    mode = report.get("mode")
    selected = STAGES.get(mode)
    expected_mode = {"pull_request": "smoke", "push": "refresh",
                     "schedule": "full", "workflow_dispatch": "full"}
    require(selected is not None and report.get("selected_stages") == list(selected)
            and expected_mode.get(checkout.get("event")) == mode,
            "Invalid stage selection or event")
    coverage = report.get("runtime_contract_coverage", {})
    require(coverage.get("schema_version") == 2 and isinstance(coverage.get("rows"), list),
            "Unsupported coverage format")
    indexed = {}
    for row in coverage["rows"]:
        key = row.get("id")
        require(key in CHECKS and key not in indexed, "Unknown or duplicate evidence identifier")
        stage, completed = CHECKS[key]
        refs = row.get("committed_refs")
        require(isinstance(refs, list) and refs and all(nonempty(ref) for ref in refs),
                f"Missing or invalid evidence references: {key}")
        for ref in dict.fromkeys(refs):
            committed_reference(root, sha, ref)
        require(row.get("evidence") == stage, f"Mismatched evidence stage: {key}")
        data = report.get(stage, {})
        status = data.get("status")
        state = data.get("state")
        if stage in {"hil", "sbom"}:
            expected = "EXTERNAL_REVIEW" if stage == "hil" else "NOT_SUPPORTED"
            valid = status == "NOT_RUN" and state == expected
        elif stage not in selected:
            expected = "SKIPPED"
            valid = status == "NOT_RUN" and state == expected
        elif status == "NOT_RUN":
            expected = state
            valid = state in {"PENDING", "BLOCKED"}
        elif status == "ERROR":
            expected = "ERROR"
            valid = state is None
        else:
            expected = completed.get(status)
            valid = state is None and expected is not None
        require(valid and row.get("status") == expected and nonempty(row.get("reason")),
                f"Invalid stage outcome or state transition: {key}")
        indexed[key] = row
    require(indexed.keys() == CHECKS.keys(), "Missing evidence rows")
    return indexed


def build(inventory, report, sha, root, archive_ref=None):
    if report is not None:
        require(nonempty(archive_ref) and len(archive_ref) <= 512
                and archive_ref.isprintable(), "Coverage requires a printable run/archive reference")
    else:
        require(archive_ref is None, "Run/archive reference requires coverage")
    checked_revision(root, sha)
    requirements = index_inventory(inventory, root, sha)
    observations = index_evidence(report, sha, root) if report is not None else {}
    rows = []
    for key, requirement in sorted(requirements.items()):
        row = dict(requirement)
        observation = observations.get(row["evidence_ref"])
        row["evidence_status"] = observation["status"] if observation else None
        row["evidence_reason"] = observation["reason"] if observation else None
        row["evidence_revision"] = sha if observation else None
        row["evidence_archive_ref"] = archive_ref if observation else None
        if row["scope"] == "outside_runtime":
            status = "not_applicable"
        elif row["scope"] == "external_review":
            status = "external_review_required"
        elif observation is None:
            status = "unverified"
        else:
            status = OUTCOMES[observation["status"]]
        row["status"] = status
        rows.append(row)
    return {"schema_version": 1, "source_revision": sha, "scope": inventory["scope"],
            "release_decision": "HOLD", "evidence_archive_ref": archive_ref, "rows": rows}


def render_markdown(matrix):
    def cell(item):
        text = str(item) if item is not None else "Unavailable"
        return text.replace("|", "\\|").replace("\r", " ").replace("\n", " ")

    out = ["# Requirements-to-evidence traceability", "",
           f"Source revision: `{matrix['source_revision']}`.",
           "Scope: synthetic replay only. Release decision: HOLD.", "",
           "Run/archive reference (reviewer supplied, not authenticated): "
           + cell(matrix["evidence_archive_ref"]), "",
           "| Requirement | Scope | Source material | Implementation | Verification | Evidence | Status | Rationale |",
           "| --- | --- | --- | --- | --- | --- | --- | --- |"]
    for row in matrix["rows"]:
        evidence = f"{row['evidence_ref'] or 'None'}: {row['evidence_status'] or 'Unavailable'}"
        if row["evidence_reason"]:
            evidence += f" ({row['evidence_reason']})"
        out.append("| " + " | ".join(map(cell, (
            f"{row['id']} — {row['summary']}", row["scope"], row["source_material"],
            ", ".join(row["implementation_refs"]) or None, row["verification_method"],
            evidence, row["status"], row["rationale"],
        ))) + " |")
    return "\n".join(out) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path.cwd())
    parser.add_argument("--inventory", type=Path, required=True)
    parser.add_argument("--coverage", type=Path)
    parser.add_argument("--archive-ref", help="Reviewer-supplied CI run or archive reference")
    parser.add_argument("--expected-sha", required=True)
    parser.add_argument("--format", choices=("json", "markdown"), default="markdown")
    args = parser.parse_args()
    try:
        matrix = build(load(args.inventory), load(args.coverage) if args.coverage else None,
                       args.expected_sha, args.repo, args.archive_ref)
        print(json.dumps(matrix, indent=2, sort_keys=True) if args.format == "json"
              else render_markdown(matrix), end="\n" if args.format == "json" else "")
        return 0
    except (OSError, ValueError, TypeError, KeyError, AttributeError, subprocess.SubprocessError) as exc:
        print(f"Traceability input rejected: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
