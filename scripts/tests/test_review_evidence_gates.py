import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
GATES = [f"G{i}" for i in range(1, 8)]


class ReviewGateTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bundle = self.root / "evidence.tgz"
        self.reviews = self.root / "reviews.json"
        self.checks = [
            {"id": "synthetic", "requirements": ["example"], "gates": GATES,
             "files": ["fixture.txt"], "status": "recorded", "reason": None}
        ]
        self.package()
        self.document = {
            "scope": "synthetic_offline_review", "generation_id": self.generation,
            "waivable_gates": [],
            "reviews": [
                {"gate": gate, "author": "example-author", "reviewer": "example-reviewer",
                 "reviewed_on": "2026-12-20", "outcome": "pass"}
                for gate in GATES
            ],
            "exceptions": [],
        }

    def run_script(self, script, *args):
        return subprocess.run(
            [sys.executable, "-B", str(SCRIPTS / script), *map(str, args)],
            capture_output=True, text=True, check=False,
        )

    def package(self):
        self.bundle.unlink(missing_ok=True)
        artifact = self.root / "fixture.txt"
        artifact.write_text("synthetic observation\n", encoding="utf-8")
        meta = self.root / "meta.json"
        meta.write_text(json.dumps({
            "checks": self.checks,
            "build": {"source_revision": None, "toolchain": None, "dependency_inventory": None},
            "retention": {"policy_reference": None, "retain_until": None},
            "correction": None,
        }), encoding="utf-8")
        packaged = self.run_script("package_audit_bundle.py", "--out", self.bundle,
                                   "--metadata", meta, artifact)
        self.assertEqual(packaged.returncode, 0, packaged.stderr)
        result = self.run_script("package_audit_bundle.py", "--verify", self.bundle)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.generation = json.loads(result.stdout)["generation_id"]

    def review(self, expected=0, pin=None, as_of="2026-12-22"):
        self.reviews.write_text(json.dumps(self.document), encoding="utf-8")
        result = self.run_script("review_evidence_gates.py", "--bundle", self.bundle,
                                 "--reviews", self.reviews, "--as-of", as_of,
                                 "--expected-generation", pin or self.generation)
        self.assertEqual(result.returncode, expected, result.stdout + result.stderr)
        report = json.loads(result.stdout)
        self.assertFalse(report["deployment_authorized"])
        self.assertEqual(report["bundle_review_status"], "HOLD")
        return report

    def test_integrity_alone_is_not_review(self):
        self.document["reviews"] = []
        self.assertEqual(self.review(1)["gates"]["G1"]["reason"], "missing_review")

    def test_complete_synthetic_records_still_do_not_authorize(self):
        report = self.review()
        self.assertEqual(report["offline_review_state"], "RECORDS_COMPLETE")
        self.assertEqual(set(report["gates"]), set(GATES))

    def test_missing_evidence_cannot_be_waived(self):
        self.checks[0]["gates"] = GATES[1:]
        self.checks.append({
            "id": "unknown", "requirements": ["example"], "gates": ["G1"],
            "files": [], "status": "unknown", "reason": "not observed",
        })
        self.package()
        self.document["generation_id"] = self.generation
        self.document["reviews"][0]["outcome"] = "blocked"
        self.document["waivable_gates"] = ["G1"]
        self.document["exceptions"] = [
            {"gate": "G1", "owner": "example-owner", "expires_on": "2026-12-25", "reason": "example"}
        ]
        self.assertEqual(self.review(1)["gates"]["G1"]["reason"], "missing_or_unknown_evidence")

    def test_exception_expiry_owner_and_nonwaivable_conditions(self):
        self.document["reviews"][0]["outcome"] = "blocked"
        self.document["exceptions"] = [
            {"gate": "G1", "owner": "example-owner", "expires_on": "2026-12-23", "reason": "example"}
        ]
        self.assertEqual(self.review(1)["gates"]["G1"]["reason"], "nonwaivable_gate")
        self.document["waivable_gates"] = ["G1"]
        self.assertEqual(self.review()["gates"]["G1"]["state"], "EXCEPTION_RECORDED")
        self.assertEqual(self.review(1, as_of="2026-12-23")["gates"]["G1"]["reason"],
                         "expired_exception")
        self.document["exceptions"][0]["owner"] = "EXAMPLE-REVIEWER"
        self.assertEqual(self.review(1)["gates"]["G1"]["reason"],
                         "reviewer_matches_exception_owner")

    def test_same_declared_reviewer_and_future_review_hold(self):
        self.document["reviews"][0]["reviewer"] = "EXAMPLE-AUTHOR"
        self.document["reviews"][1]["reviewed_on"] = "2026-12-23"
        report = self.review(1)
        self.assertEqual(report["gates"]["G1"]["reason"], "reviewer_matches_author")
        self.assertEqual(report["gates"]["G2"]["reason"], "future_review")

    def test_invalid_pin_duplicate_and_wrong_generation_hold(self):
        self.assertEqual(self.review(2, pin="0" * 64)["offline_review_state"], "HOLD")
        self.document["generation_id"] = "1" * 64
        self.assertEqual(self.review(2)["offline_review_state"], "HOLD")
        self.document["generation_id"] = self.generation
        self.document["reviews"].pop()
        self.document["reviews"].append(self.document["reviews"][0])
        self.assertIn("duplicate", self.review(2)["error"])


if __name__ == "__main__":
    unittest.main()
