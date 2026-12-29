import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import evidence_ci as ci


class EvidenceTests(unittest.TestCase):
    def test_rustsec_statuses_and_bounded_ids(self):
        def report(n=0, warnings=None):
            return json.dumps({
                "database": {"advisory-count": 500},
                "lockfile": {"dependency-count": 20},
                "vulnerabilities": {
                    "found": bool(n), "count": n,
                    "list": [{"advisory": {"id": "RUSTSEC-2000-0001", "url": "not-uploaded"}, "package": {"name": "demo", "version": "1.2.3"}}] * n,
                },
                "warnings": warnings or {},
            }).encode()

        self.assertEqual(ci.audit_result(0, report())["status"], "NO_FINDINGS")
        findings = ci.audit_result(1, report(65))
        self.assertEqual(findings["status"], "FINDINGS")
        self.assertEqual(findings["vulnerability_count"], 65)
        self.assertEqual(len(findings["findings"]), 25)
        self.assertEqual(findings["findings_omitted"], 40)
        self.assertEqual(findings["findings"][0], {
            "kind": "vulnerability", "package": "demo", "version": "1.2.3", "advisory_id": "RUSTSEC-2000-0001",
        })
        self.assertNotIn("not-uploaded", json.dumps(findings))
        warning = ci.audit_result(0, report(warnings={"yanked": [{
            "package": {"name": "demo", "version": "1.2.3"}, "advisory": None,
        }]}))
        self.assertEqual(warning["status"], "FINDINGS")
        self.assertEqual(warning["findings"], [{
            "kind": "yanked", "package": "demo", "version": "1.2.3", "advisory_id": None,
        }])
        for code, raw in ((2, report()), (1, report()), (0, b"not JSON"),
                          (0, report().replace(b'"advisory-count": 500', b'"advisory-count": 0'))):
            with self.subTest(code=code), self.assertRaises(ValueError):
                ci.audit_result(code, raw)

    def test_selection_and_error_statuses(self):
        repo = Path(__file__).resolve().parents[2]
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            subprocess.run(["git", "-C", str(root), "init", "-q"], check=True)
            paths = {path for group in ci.CATALOG.values() for path in group}
            for path in paths:
                dst = root / path
                dst.parent.mkdir(parents=True, exist_ok=True)
                dst.write_bytes((repo / path).read_bytes())
            inventory_script = root / "scripts/cargo-lock-inventory.py"
            self.assertTrue(inventory_script.is_file())
            subprocess.run(["git", "add", "."], cwd=root, check=True)
            subprocess.run([
                "git", "-c", "user.email=ci@example.invalid", "-c", "user.name=CI Fixture",
                "-c", "commit.gpgsign=false", "commit", "-qm", "fixtures",
            ], cwd=root, check=True)
            sha = ci.git(root, "rev-parse", "HEAD").decode().strip()
            env = dict(os.environ, GITHUB_SHA=sha, GITHUB_EVENT_NAME="pull_request")
            script = [sys.executable, str(SCRIPTS / "evidence_ci.py"), "smoke"]
            out = root / "output"
            subprocess.run([*script, str(out)], cwd=root, env=env, check=True)
            report = json.loads((out / "coverage.json").read_text())
            self.assertEqual(report["checkout"]["sha"], sha)
            self.assertEqual(report["release_decision"], "HOLD")
            self.assertEqual(report["synthetic_canary"]["synthetic_decisions"], ["ELIGIBLE_FOR_REVIEW", "HOLD"])
            coverage = report["runtime_contract_coverage"]
            self.assertEqual(report["selected_stages"], ["synthetic_canary"])
            self.assertEqual(coverage["schema_version"], 2)
            self.assertEqual([x["id"] for x in coverage["rows"]], [f"VELOX-EV-{i:03}" for i in range(1, 7)])
            self.assertEqual([x["status"] for x in coverage["rows"]],
                             ["PASS", "SKIPPED", "SKIPPED", "SKIPPED", "EXTERNAL_REVIEW", "NOT_SUPPORTED"])
            for field in ("rustsec", "benchmarks", "lockfile_inventory"):
                self.assertEqual(report[field]["status"], "NOT_RUN")
                self.assertEqual(report[field]["state"], "SKIPPED")
                self.assertEqual(report[field]["reason"], "not_selected_in_this_mode")
            self.assertEqual(report["hil"]["status"], "NOT_RUN")
            self.assertEqual(report["hil"]["state"], "EXTERNAL_REVIEW")
            self.assertEqual(report["sbom"]["status"], "NOT_RUN")
            self.assertEqual(report["sbom"]["state"], "NOT_SUPPORTED")
            bad = root / "mismatch"
            result = subprocess.run([*script, str(bad)], cwd=root,
                                    env=dict(env, GITHUB_SHA="0" * 40), check=False)
            self.assertEqual(result.returncode, 1)
            bad_report = json.loads((bad / "coverage.json").read_text())
            self.assertEqual(bad_report["checkout"]["status"], "ERROR")
            self.assertEqual(bad_report["synthetic_canary"]["status"], "NOT_RUN")
            self.assertEqual(bad_report["synthetic_canary"]["state"], "BLOCKED")

            def scan_failure(_repo, _work, status):
                status["stage"] = "download_tool"
                raise subprocess.TimeoutExpired("synthetic", 1)

            def benchmark_failure(_repo, _work, _out, status):
                status.update(stage="benchmark", partial_artifact=True)
                raise ValueError("fixture failure")

            summary = root / "summary.md"
            with (
                patch.object(Path, "cwd", return_value=root),
                patch.dict(os.environ, dict(env, GITHUB_EVENT_NAME="workflow_dispatch",
                                           GITHUB_STEP_SUMMARY=str(summary))),
                patch.object(ci, "rustsec", side_effect=scan_failure),
                patch.object(ci, "benchmarks", side_effect=benchmark_failure),
            ):
                full = root / "full"
                self.assertEqual(ci.main("full", full), 1)
            full_report = json.loads((full / "coverage.json").read_text())
            self.assertEqual(full_report["selected_stages"], list(ci.MODE_STAGES["full"]))
            scan, bench = full_report["runtime_contract_coverage"]["rows"][2:4]
            self.assertEqual((scan["status"], scan["reason"], scan["stage"], scan["error_type"]),
                             ("ERROR", "collection_error", "download_tool", "TimeoutExpired"))
            self.assertEqual(bench["status"], "ERROR")
            self.assertTrue(bench["partial_artifact"])
            self.assertIn("partial artifact retained", summary.read_text())

    def test_complete_benchmark_is_not_a_partial_artifact(self):
        compiler = b"rustc 1.100.1 (20ddd0171 2026-11-25)"
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            result = {"status": "ERROR"}
            reports = {"ring": {"conditions": {case: {} for case in ci.RING_CASES}}, "dictionary": {}}
            with (
                patch.object(ci, "run", return_value=subprocess.CompletedProcess([], 0, stdout=compiler)),
                patch.object(ci, "benchmark_results", return_value=reports),
            ):
                ci.benchmarks(root, root, root, result)
            self.assertEqual(result["status"], "MEASURED")
            self.assertNotIn("partial_artifact", result)

    def test_partial_benchmark_artifact_omits_raw_content(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            (root / "ring-hot-path.txt").write_text(
                'not uploaded\n'
                '{"condition":"spmr_stalled_reader","produced":10000,"capacity":256,'
                '"first_retained_value":9744,"reported_overruns":9744,"extra":"not uploaded"}\n'
            )
            reports = ci.benchmark_results(root)
            self.assertEqual(reports["ring"]["conditions"]["spmr_stalled_reader"]["reported_overruns"], 9744)
            self.assertNotIn("not uploaded", json.dumps(reports))
            self.assertNotIn("dictionary", reports)


if __name__ == "__main__":
    unittest.main()
