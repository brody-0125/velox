import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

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

    def test_hil_is_not_run_and_no_external_scan_in_smoke(self):
        repo = Path(__file__).resolve().parents[2]
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            subprocess.run(["git", "-C", str(root), "init", "-q"], check=True)
            paths = {path for group in ci.CATALOG.values() for path in group}
            for path in paths:
                dst = root / path
                dst.parent.mkdir(parents=True, exist_ok=True)
                dst.write_bytes((repo / path).read_bytes())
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
            coverage = report["lab_contract_coverage"]
            self.assertEqual(coverage["schema_version"], 1)
            self.assertEqual([x["id"] for x in coverage["rows"]], [f"LAB-EV-{i:03}" for i in range(1, 7)])
            self.assertEqual([x["status"] for x in coverage["rows"]],
                             ["PASS", "NOT_RUN", "NOT_RUN", "NOT_RUN", "EXTERNAL_REVIEW", "NOT_RUN"])
            for field in ("hil", "rustsec", "benchmarks", "lockfile_inventory", "sbom"):
                self.assertEqual(report[field]["status"], "NOT_RUN")
            bad = root / "mismatch"
            result = subprocess.run([*script, str(bad)], cwd=root,
                                    env=dict(env, GITHUB_SHA="0" * 40), check=False)
            self.assertEqual(result.returncode, 1)
            self.assertEqual(json.loads((bad / "coverage.json").read_text())["checkout"]["status"], "ERROR")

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
