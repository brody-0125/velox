"""Collect bounded public-safe runtime metadata, not release authorization."""

import copy
import hashlib
import json
import math
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile

from evaluate_canary_gate import evaluate

AUDIT_VERSION = "0.22.0"
AUDIT_ASSET = f"cargo-audit-x86_64-unknown-linux-gnu-v{AUDIT_VERSION}"
AUDIT_SHA256 = "210d47f963a3570bd47645c983893bdbcb562a0cbc440d8b0aafc250bfefe118"
AUDIT_DB = "https://github.com/RustSec/advisory-db.git"
SHA = re.compile(r"[0-9a-f]{40}")
FIXTURE = "release/examples/campaign_vehicle_matrix.json"
MODE_STAGES = {
    "smoke": ("synthetic_canary",),
    "refresh": ("synthetic_canary", "lockfile_inventory", "rustsec"),
    "full": ("synthetic_canary", "lockfile_inventory", "rustsec", "benchmarks"),
}
CATALOG = {
    "synthetic_canary": [FIXTURE, "scripts/evaluate_canary_gate.py"],
    "lockfile_inventory": ["Cargo.lock", "scripts/cargo-lock-inventory.py"],
    "ring_hot_path": ["crates/runtime/velox-shm-ipc/benches/ring_hot_path.rs", "scripts/run_benchmarks.sh"],
    "dictionary_benchmark": [
        "crates/delivery/velox-bridge/examples/train_local_dictionary.rs", "scripts/run_benchmarks.sh",
    ],
    "hil": ["release/examples/hil-report-template.json"],
}
RING_CASES = {
    "frame_construction_only", "spsc_one_reader", "spmr_one_reader",
    "spmr_four_readers", "spmr_stalled_reader",
}
DICT_SUMMARY = {
    "dictionary_bytes", "dict_id", "training_seed", "holdout_seed", "training_batches",
    "holdout_batches", "input_bytes", "training_ms",
}
DICT_LEVEL = {
    "level", "baseline_compressed_bytes", "dict_compressed_bytes", "baseline_compress_ns",
    "dict_compress_ns", "verified_batches",
}


def run(args, *, cwd, timeout=30, check=True, env=None, output=None):
    return subprocess.run(
        args, cwd=cwd, timeout=timeout, check=check, env=env,
        stdout=output if output is not None else subprocess.PIPE,
        stderr=output if output is not None else subprocess.PIPE,
    )


def git(repo, *args):
    return run(["git", *args], cwd=repo).stdout


def checked_head(repo, expected):
    head = git(repo, "rev-parse", "--verify", "HEAD").decode().strip()
    if not SHA.fullmatch(expected) or expected != head:
        raise ValueError("Checkout does not match the Actions event SHA")
    return head


def record(path, data):
    tmp = path.with_suffix(".tmp")
    raw = json.dumps(data, allow_nan=False, indent=2, sort_keys=True) + "\n"
    if len(raw.encode()) > 256 * 1024:
        raise ValueError("Evidence artifact exceeds the size cap")
    tmp.write_text(raw, encoding="utf-8")
    tmp.replace(path)


def catalog(repo):
    def item(path):
        blob = git(repo, "show", f"HEAD:{path}")
        return {"path": path, "sha256": hashlib.sha256(blob).hexdigest()}

    return {key: [item(path) for path in paths] for key, paths in CATALOG.items()}


def canary_smoke(repo):
    original = json.loads(git(repo, "show", f"HEAD:{FIXTURE}"))
    missing = copy.deepcopy(original)
    del missing["rings"][0]["metrics"]
    positive = evaluate(original)
    negative = evaluate(missing)
    if (positive["decision"], negative["decision"]) != ("ELIGIBLE_FOR_REVIEW", "HOLD") or any(
        result["matrix_updated"] for result in (positive, negative)
    ):
        raise ValueError("Synthetic canary outcomes differ from the fixture contract")
    return {"status": "PASS", "synthetic_decisions": ["ELIGIBLE_FOR_REVIEW", "HOLD"]}


def finding(item, kind):
    package = item["package"]
    name, version = package["name"], package["version"]
    if not isinstance(name, str) or not re.fullmatch(r"[a-zA-Z0-9_-]{1,128}", name):
        raise ValueError("Unexpected RustSec package name")
    if not isinstance(version, str) or not re.fullmatch(r"[0-9][a-zA-Z0-9.+-]{0,127}", version):
        raise ValueError("Unexpected RustSec package version")
    advisory = item.get("advisory")
    advisory_id = advisory.get("id") if isinstance(advisory, dict) else None
    if advisory_id is not None and (
        not isinstance(advisory_id, str) or not re.fullmatch(r"RUSTSEC-[0-9]{4}-[0-9]{4,8}", advisory_id)
    ):
        raise ValueError("Unexpected advisory identifier")
    if kind == "vulnerability" and advisory_id is None:
        raise ValueError("Vulnerability is missing its advisory identifier")
    return {"kind": kind, "package": name, "version": version, "advisory_id": advisory_id}


def audit_result(code, raw):
    if code not in (0, 1) or len(raw) > 2 * 1024 * 1024:
        raise ValueError("RustSec did not produce a usable scan")
    report = json.loads(raw)
    findings = report["vulnerabilities"]
    items, count = findings["list"], findings["count"]
    warnings = report["warnings"]
    advisory_count = report["database"]["advisory-count"]
    dependency_count = report["lockfile"]["dependency-count"]
    if (
        type(advisory_count) is not int or advisory_count <= 0
        or type(dependency_count) is not int or dependency_count <= 0
        or not isinstance(items, list) or type(count) is not int or count != len(items)
        or type(findings["found"]) is not bool or findings["found"] != bool(count)
        or not isinstance(warnings, dict) or any(not isinstance(v, list) for v in warnings.values())
    ):
        raise ValueError("Unusable RustSec JSON report")
    warning_count = sum(map(len, warnings.values()))
    if code == 1 and count + warning_count == 0:
        raise ValueError("RustSec failure is not explained by findings")
    permitted_warnings = {"notice", "unmaintained", "unsound", "yanked"}
    if not warnings.keys() <= permitted_warnings:
        raise ValueError("Unexpected RustSec warning category")
    vuln_rows = [finding(item, "vulnerability") for item in items]
    warning_rows = [
        finding(item, kind) for kind, entries in sorted(warnings.items()) for item in entries
    ]
    key = lambda row: (row["kind"], row["package"], row["version"], row["advisory_id"] or "")
    findings_reported = sorted(vuln_rows, key=key)[:25] + sorted(warning_rows, key=key)[:25]
    return {
        "status": "FINDINGS" if count + warning_count else "NO_FINDINGS",
        "advisory_count": advisory_count, "dependency_count": dependency_count,
        "vulnerability_count": count, "warning_count": warning_count, "findings": findings_reported,
        "findings_omitted": count + warning_count - len(findings_reported),
    }


def rustsec(repo, work, result):
    result.update(tool=f"cargo-audit {AUDIT_VERSION}", archive_sha256=AUDIT_SHA256, advisory_db=AUDIT_DB)
    result["stage"] = "download_tool"
    archive = work / "audit.tgz"
    run([
        "curl", "-fLsS", "--proto", "=https", "--proto-redir", "=https", "--max-time", "90",
        "--max-filesize", "10000000", "--output", str(archive),
        f"https://github.com/RustSec/rustsec/releases/download/cargo-audit/v{AUDIT_VERSION}/{AUDIT_ASSET}.tgz",
    ], cwd=work, timeout=95)
    result["stage"] = "verify_tool"
    if hashlib.sha256(archive.read_bytes()).hexdigest() != AUDIT_SHA256:
        raise ValueError("RustSec release digest mismatch")
    binary = work / "cargo-audit"
    with tarfile.open(archive) as tar:
        member = tar.getmember(f"{AUDIT_ASSET}/cargo-audit")
        if not member.isfile() or member.size > 30 * 1024 * 1024:
            raise ValueError("Unexpected cargo-audit archive member")
        binary.write_bytes(tar.extractfile(member).read())
    binary.chmod(0o700)
    result["stage"] = "advisory_database"
    db = work / "advisory-db"
    run(["git", "clone", "--depth=1", AUDIT_DB, str(db)], cwd=work, timeout=75)
    commit = git(db, "rev-parse", "HEAD").decode().strip()
    if not SHA.fullmatch(commit):
        raise ValueError("Advisory database identity unavailable")
    result["advisory_db_commit"] = commit
    lockfile = work / "Cargo.lock"
    lockfile.write_bytes(git(repo, "show", "HEAD:Cargo.lock"))
    # Run outside the project, with no project/user audit configuration.
    env = dict(os.environ, HOME=str(work), CARGO_HOME=str(work / "cargo"))
    result["stage"] = "scan"
    scan = run([
        str(binary), "audit", "--no-fetch", "--json", "--db", str(db), "--file", str(lockfile),
    ], cwd=work, timeout=180, check=False, env=env)
    result.update(audit_result(scan.returncode, scan.stdout))


def numbers(row, keys):
    if not keys <= row.keys():
        raise ValueError("Incomplete benchmark metrics")
    selected = {k: row[k] for k in keys}
    if any(
        type(v) not in (int, float) or v < 0 or v > 1e18 or not math.isfinite(v)
        for v in selected.values()
    ):
        raise ValueError("Invalid numeric benchmark metric")
    return selected


def benchmark_results(work):
    rows = {}
    ring_log = work / "ring-hot-path.txt"
    if ring_log.exists():
        if ring_log.stat().st_size > 2 * 1024 * 1024:
            raise ValueError("Ring log exceeds the input cap")
        for line in ring_log.read_text(encoding="utf-8").splitlines():
            if not line.startswith("{"):
                continue
            row = json.loads(line)
            key = row.get("condition")
            if not isinstance(key, str) or key not in RING_CASES or key in rows:
                raise ValueError("Unexpected ring condition")
            keys = (
                {"produced", "capacity", "first_retained_value", "reported_overruns"}
                if key == "spmr_stalled_reader" else
                {"samples", "readers", "elapsed_seconds", "operations_per_second",
                 "p50_ns", "p95_ns", "p99_ns", "max_ns"}
            )
            rows[key] = numbers(row, keys)
    reports = {"ring": {"scope": "single-thread in-process", "conditions": rows}}
    path = work / "dictionary" / "dictionary-metrics.json"
    if path.is_file():
        if path.stat().st_size > 64 * 1024:
            raise ValueError("Dictionary report exceeds the input cap")
        raw = json.loads(path.read_text(encoding="utf-8"))
        levels = raw["levels"]
        if not isinstance(levels, list) or [row["level"] for row in levels] != [1, 2, 3]:
            raise ValueError("Expected three dictionary levels")
        reports["dictionary"] = {
            "scope": "synthetic local host", **numbers(raw, DICT_SUMMARY),
            "levels": [numbers(row, DICT_LEVEL) for row in levels],
        }
    return reports


def benchmarks(repo, work, out, result):
    result["stage"] = "toolchain"
    env = dict(os.environ, RUSTUP_TOOLCHAIN="1.100.1")
    run(["rustup", "toolchain", "install", "1.100.1", "--profile", "minimal"],
        cwd=repo, timeout=120)
    compiler = run(["rustc", "--version"], cwd=repo, timeout=15, env=env).stdout.decode().strip()
    if not re.fullmatch(r"rustc 1\.100\.1 \([0-9a-f]+ [0-9-]+\)", compiler):
        raise ValueError("Unexpected Rust compiler identity")
    result["rustc"] = compiler
    result["stage"] = "fetch_locked"
    run(["cargo", "fetch", "--locked"], cwd=repo, timeout=150, env=env)
    result["stage"] = "benchmark"
    data_dir = work / "benchmarks"
    # Save only structured measurements, including a completed ring when dictionary training fails.
    try:
        with (work / "benchmark.log").open("wb") as log:
            run(["bash", "scripts/run_benchmarks.sh", str(data_dir)],
                cwd=repo, timeout=1000, env=env, output=log)
    finally:
        reports = benchmark_results(data_dir)
        record(out / "benchmarks.json", reports)
        result["partial_artifact"] = bool(reports["ring"]["conditions"] or "dictionary" in reports)
    if reports["ring"]["conditions"].keys() != RING_CASES or "dictionary" not in reports:
        raise ValueError("Expected all synthetic benchmark results")
    result.pop("partial_artifact", None)
    result["status"] = "MEASURED"


def runtime_contracts(result):
    outcomes = {
        "PASS": ("PASS", "synthetic_contract_observed"),
        "COLLECTED": ("PASS", "lockfile_inventory_collected"),
        "NO_FINDINGS": ("PASS", "no_findings_in_scanned_snapshot"),
        "FINDINGS": ("EXTERNAL_REVIEW", "dependency_findings_require_review"),
        "MEASURED": ("PARTIAL", "synthetic_host_only"),
    }

    def row(number, purpose, evidence, refs):
        evidence_data = result[evidence]
        status = evidence_data.get("state", evidence_data["status"])
        if status == "ERROR":
            reason = "collection_error"
        else:
            status, reason = outcomes.get(status, (status, evidence_data.get("reason")))
        data = {
            "id": f"VELOX-EV-{number:03}", "purpose": purpose, "committed_refs": refs,
            "evidence": evidence, "status": status, "reason": reason,
        }
        if evidence_data["status"] == "ERROR":
            data.update(stage=evidence_data["stage"], error_type=evidence_data.get("error_type"))
        if evidence_data.get("partial_artifact"):
            data["partial_artifact"] = True
        return data

    return {
        "schema_version": 2,
        "rows": [
            row(1, "Exercise synthetic canary review and hold paths",
                "synthetic_canary", CATALOG["synthetic_canary"]),
            row(2, "Inventory the event commit's Cargo lockfile",
                "lockfile_inventory", CATALOG["lockfile_inventory"]),
            row(3, "Check locked Rust packages against a dated RustSec snapshot",
                "rustsec", CATALOG["lockfile_inventory"]),
            row(4, "Observe host-specific synthetic performance; target timing is excluded",
                "benchmarks", CATALOG["ring_hot_path"] + CATALOG["dictionary_benchmark"]),
            row(5, "Require separately collected target and HIL evidence", "hil", CATALOG["hil"]),
            row(6, "Track the deferred SBOM separately from lockfile inventory",
                "sbom", ["scripts/cargo-lock-inventory.py"]),
        ],
    }


def write_summary(result):
    path = os.environ.get("GITHUB_STEP_SUMMARY")
    if not path:
        return
    with Path(path).open("a", encoding="utf-8") as stream:
        stream.write("\n### Synthetic replay evidence\n\n")
        stream.write(f"Mode: `{result['mode']}`; release decision: `HOLD`\n\n")
        stream.write("Selected: " + ", ".join(f"`{stage}`" for stage in result["selected_stages"]) + ".\n\n")
        stream.write("| Contract | Evidence | Status | Reason |\n| --- | --- | --- | --- |\n")
        for row in result["runtime_contract_coverage"]["rows"]:
            reason = row["reason"]
            if row.get("stage"):
                reason += f" ({row['stage']})"
            if row.get("partial_artifact") and row["status"] == "ERROR":
                reason += "; partial artifact retained"
            stream.write(f"| {row['id']} | {row['evidence']} | {row['status']} | {reason} |\n")


def main(mode, out):
    repo = Path.cwd()
    out.mkdir()
    path = out / "coverage.json"
    result = {
        "scope": "public-safe synthetic replay only", "mode": mode, "release_decision": "HOLD",
        "checkout": {"status": "PENDING"}, "catalog": {},
        "selected_stages": list(MODE_STAGES[mode]),
        "hil": {"status": "NOT_RUN", "state": "EXTERNAL_REVIEW", "reason": "target_evidence_not_collected_by_hosted_ci"},
        "sbom": {"status": "NOT_RUN", "state": "NOT_SUPPORTED", "reason": "component_inventory_is_not_a_product_sbom"},
    }
    for stage in MODE_STAGES["full"]:
        result[stage] = (
            {"status": "NOT_RUN", "state": "PENDING", "reason": "not_started"}
            if stage in MODE_STAGES[mode] else
            {"status": "NOT_RUN", "state": "SKIPPED", "reason": "not_selected_in_this_mode"}
        )

    def save():
        result["runtime_contract_coverage"] = runtime_contracts(result)
        record(path, result)

    save()

    def step(name, fn):
        stage = result[name]
        stage.pop("state", None)
        stage.pop("reason", None)
        stage.update(status="ERROR", stage="setup")
        try:
            fn(stage)
        except (OSError, ValueError, KeyError, TypeError, OverflowError, subprocess.SubprocessError, tarfile.TarError) as exc:
            stage["error_type"] = type(exc).__name__  # No private paths or unfiltered logs.
        finally:
            save()

    def provenance(status):
        event = os.environ["GITHUB_EVENT_NAME"]
        expected_mode = {
            "pull_request": "smoke", "push": "refresh", "schedule": "full", "workflow_dispatch": "full",
        }
        if expected_mode.get(event) != mode:
            raise ValueError("Unexpected trigger and evidence mode")
        head = checked_head(repo, os.environ["GITHUB_SHA"])
        lock = git(repo, "show", "HEAD:Cargo.lock")
        result["catalog"] = catalog(repo)
        status.update(
            status="PASS", event=event, sha=head,
            cargo_lock_sha256=hashlib.sha256(lock).hexdigest(),
            runner={key: re.sub(r"[^a-zA-Z0-9._-]", "?", os.environ.get(key, "unknown")[:60])
                    for key in ("RUNNER_OS", "RUNNER_ARCH", "ImageOS", "ImageVersion")},
        )

    def smoke(status):
        status.update(canary_smoke(repo))

    def inventory(status):
        data = json.loads(run([sys.executable, "scripts/cargo-lock-inventory.py", "Cargo.lock"], cwd=repo).stdout)
        if data["lock_sha256"] != result["checkout"]["cargo_lock_sha256"]:
            raise ValueError("Working tree lockfile differs from the event commit")
        record(out / "cargo-inventory.json", data)
        status.update(status="COLLECTED", package_count=len(data["packages"]))

    step("checkout", provenance)
    if result["checkout"]["status"] != "PASS":
        for stage in MODE_STAGES[mode]:
            result[stage].update(state="BLOCKED", reason="checkout_verification_failed")
        save()
        write_summary(result)
        return 1
    step("synthetic_canary", smoke)
    if mode != "smoke":
        step("lockfile_inventory", inventory)
        with tempfile.TemporaryDirectory(prefix="velox-evidence-") as td:
            work = Path(td)
            step("rustsec", lambda status: rustsec(repo, work, status))
            if mode == "full":
                step("benchmarks", lambda status: benchmarks(repo, work, out, status))
    write_summary(result)
    # Known findings are advisory; infrastructure errors fail only this separate workflow.
    return int(any(isinstance(v, dict) and v.get("status") == "ERROR" for v in result.values()))


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in {"smoke", "refresh", "full"}:
        sys.exit("usage: evidence_ci.py smoke|refresh|full NEW_OUTPUT_DIRECTORY")
    sys.exit(main(sys.argv[1], Path(sys.argv[2]).resolve()))
