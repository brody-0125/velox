import copy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import render_requirement_trace as trace


class TraceTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.inventory = json.loads(
            (SCRIPTS.parent / "release/examples/runtime-requirements.json").read_text()
        )
        for row in self.inventory["rows"]:
            for ref in row["implementation_refs"]:
                path = self.root / ref
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text("standalone synthetic test reference\n")
        self.git("init", "-q")
        self.git("add", ".")
        self.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                 "-c", "commit.gpgsign=false", "commit", "-qm", "synthetic test")
        self.sha = self.git("rev-parse", "HEAD").stdout.strip()
        self.report = {
            "scope": "public-safe synthetic replay only",
            "release_decision": "HOLD",
            "checkout": {"status": "PASS", "sha": self.sha, "event": "pull_request"},
            "mode": "smoke", "selected_stages": ["synthetic_canary"],
            "runtime_contract_coverage": {"schema_version": 2, "rows": []},
        }
        states = ["PASS", "SKIPPED", "SKIPPED", "SKIPPED", "EXTERNAL_REVIEW", "NOT_SUPPORTED"]
        for i, ((key, (stage, _)), state) in enumerate(zip(trace.CHECKS.items(), states)):
            self.report[stage] = ({"status": "PASS"} if state == "PASS" else
                                  {"status": "NOT_RUN", "state": state})
            self.report["runtime_contract_coverage"]["rows"].append({
                "id": key, "evidence": stage, "status": state, "reason": "fixture only",
                "committed_refs": list(self.inventory["rows"][i]["implementation_refs"]),
            })

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.root, capture_output=True,
                              text=True, check=True)

    def build(self, inventory=None, report=None):
        return trace.build(inventory or self.inventory,
                           self.report if report is None else report, self.sha, self.root, "fixture run #1")

    def test_smoke_only_observed(self):
        matrix = self.build()
        self.assertEqual([r["status"] for r in matrix["rows"]], [
            "implemented", "unverified", "unverified", "unverified",
            "external_review_required", "external_review_required",
            "external_review_required", "not_applicable",
        ])
        self.assertEqual(matrix["rows"][0]["evidence_revision"], self.sha)
        self.assertEqual(matrix["rows"][0]["evidence_archive_ref"], "fixture run #1")
        self.assertIsNone(matrix["rows"][6]["evidence_archive_ref"])
        self.assertIsNone(matrix["rows"][6]["evidence_revision"])
        self.assertEqual(matrix["release_decision"], "HOLD")
        self.assertIn("unavailable", trace.render_markdown(matrix))

    def test_no_report_never_implements(self):
        rows = trace.build(self.inventory, None, self.sha, self.root)["rows"]
        self.assertTrue(all(r["status"] != "implemented" for r in rows))

    def test_report_requires_archive_reference(self):
        for ref in (None, "", " ", "two\nlines", "a" * 513):
            with self.subTest(ref=ref), self.assertRaisesRegex(ValueError, "run/archive reference"):
                trace.build(self.inventory, self.report, self.sha, self.root, ref)
        with self.assertRaisesRegex(ValueError, "requires coverage"):
            trace.build(self.inventory, None, self.sha, self.root, "fixture run #1")

    def test_distinct_runs_same_revision(self):
        first = self.build()
        second = trace.build(self.inventory, self.report, self.sha, self.root, "fixture run #2")
        self.assertEqual(first["source_revision"], second["source_revision"])
        self.assertNotEqual(first["evidence_archive_ref"], second["evidence_archive_ref"])
        self.assertIn("fixture run #2", trace.render_markdown(second))

    def test_full_host_result_is_partial(self):
        self.report["mode"] = "full"
        self.report["checkout"]["event"] = "workflow_dispatch"
        self.report["selected_stages"] = list(trace.STAGES["full"])
        for i, status, outcome in [(1, "COLLECTED", "PASS"),
                                   (2, "FINDINGS", "EXTERNAL_REVIEW"),
                                   (3, "MEASURED", "PARTIAL")]:
            row = self.report["runtime_contract_coverage"]["rows"][i]
            row["status"] = outcome
            self.report[row["evidence"]] = {"status": status}
        matrix = self.build()
        self.assertEqual([r["status"] for r in matrix["rows"][:4]],
                         ["implemented", "implemented", "external_review_required", "partially_covered"])

    def test_unexecuted_cannot_be_pass(self):
        self.report["runtime_contract_coverage"]["rows"][1]["status"] = "PASS"
        with self.assertRaisesRegex(ValueError, "state transition"):
            self.build()

    def test_selected_pending_cannot_be_pass(self):
        self.report["synthetic_canary"] = {"status": "NOT_RUN", "state": "PENDING"}
        with self.assertRaisesRegex(ValueError, "state transition"):
            self.build()

    def test_sha_mismatch_and_missing_checkout(self):
        for checkout in ({"status": "PASS", "sha": "f" * 40},
                         {"status": "ERROR"}, {}):
            with self.subTest(checkout=checkout):
                self.report["checkout"] = checkout
                with self.assertRaisesRegex(ValueError, "checkout"):
                    self.build()

    def test_duplicate_requirement_and_evidence_ids(self):
        duplicate = copy.deepcopy(self.inventory)
        duplicate["rows"].append(duplicate["rows"][0])
        with self.assertRaisesRegex(ValueError, "duplicate requirement"):
            self.build(inventory=duplicate)
        rows = self.report["runtime_contract_coverage"]["rows"]
        rows.append(rows[0])
        with self.assertRaisesRegex(ValueError, "duplicate evidence"):
            self.build()

    def test_missing_references(self):
        self.inventory["rows"][0]["implementation_refs"] = ["not-committed.py"]
        with self.assertRaisesRegex(ValueError, "Reference not present"):
            self.build()

    def test_missing_committed_evidence_ref(self):
        self.report["runtime_contract_coverage"]["rows"][0]["committed_refs"] = ["missing.py"]
        with self.assertRaisesRegex(ValueError, "Reference not present"):
            self.build()

    def test_invalid_event_mode(self):
        self.report["checkout"]["event"] = "push"
        with self.assertRaisesRegex(ValueError, "stage selection"):
            self.build()

    def test_repeated_committed_evidence_reference(self):
        row = self.report["runtime_contract_coverage"]["rows"][3]
        row["committed_refs"].append(row["committed_refs"][0])
        self.assertEqual(self.build()["rows"][3]["status"], "unverified")

    def test_duplicate_inventory_refs_still_rejected(self):
        refs = self.inventory["rows"][0]["implementation_refs"]
        refs.append(refs[0])
        with self.assertRaisesRegex(ValueError, "Invalid implementation references"):
            self.build()

    def test_coverage_schema_must_be_v2(self):
        self.report["runtime_contract_coverage"]["schema_version"] = 1
        with self.assertRaisesRegex(ValueError, "Unsupported coverage format"):
            self.build()

    def test_missing_evidence_row(self):
        self.report["runtime_contract_coverage"]["rows"].pop()
        with self.assertRaisesRegex(ValueError, "Missing evidence rows"):
            self.build()

    def test_external_and_outside_rows_cannot_claim_local_evidence(self):
        for i in (6, 7):
            changed = copy.deepcopy(self.inventory)
            changed["rows"][i]["evidence_ref"] = "VELOX-EV-001"
            with self.assertRaisesRegex(ValueError, "external references|Out-of-scope row"):
                self.build(inventory=changed)

    def test_cli_outputs_both_formats(self):
        inventory = self.root / "inventory.json"
        inventory.write_text(json.dumps(self.inventory))
        report = self.root / "coverage.json"
        report.write_text(json.dumps(self.report))
        cmd = [sys.executable, str(SCRIPTS / "render_requirement_trace.py"),
               "--repo", str(self.root), "--inventory", str(inventory),
               "--coverage", str(report), "--archive-ref", "fixture run #1", "--expected-sha", self.sha]
        for fmt in ("json", "markdown"):
            result = subprocess.run([*cmd, "--format", fmt], capture_output=True, text=True, check=True)
            if fmt == "json":
                self.assertEqual(json.loads(result.stdout)["source_revision"], self.sha)
                self.assertEqual(json.loads(result.stdout)["evidence_archive_ref"], "fixture run #1")
            else:
                self.assertIn("VELOX-REQ-001", result.stdout)
                self.assertIn("fixture run #1", result.stdout)


class CommittedInventoryTests(unittest.TestCase):
    def test_inventory_references_in_real_checkout(self):
        root = SCRIPTS.parent
        if not (root / ".git").exists():
            self.skipTest("standalone file fixture, not a repository checkout")
        sha = subprocess.run(["git", "rev-parse", "HEAD"], cwd=root, check=True,
                             capture_output=True, text=True).stdout.strip()
        inventory = trace.load(root / "release/examples/runtime-requirements.json")
        result = trace.build(inventory, None, sha, root)
        self.assertEqual(result["source_revision"], sha)
        self.assertTrue(all(row["status"] != "implemented" for row in result["rows"]))


if __name__ == "__main__":
    unittest.main()
