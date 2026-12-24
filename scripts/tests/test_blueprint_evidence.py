import hashlib
import json
import os
import shutil
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts/collect_blueprint_evidence.py"
EXAMPLES = ROOT / "blueprints/examples"


class BlueprintEvidenceTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)
        self.current = EXAMPLES / "reference-v2.json"
        self.baseline = EXAMPLES / "reference-v1.json"

    def run_cli(self, *extra, current=None, folder="evidence"):
        output = self.work / folder
        r = subprocess.run([sys.executable, str(SCRIPT), str(current or self.current),
                            "--output-dir", str(output), *map(str, extra)],
                           cwd=self.work, capture_output=True, text=True)
        return r, output

    def test_explicit_baseline_and_receipt(self):
        r, out = self.run_cli("--baseline", self.baseline)
        self.assertEqual(r.returncode, 0, r.stderr)
        receipt = json.loads((out / "receipt.json").read_text())
        self.assertEqual(receipt["current"]["revision"], 2)
        self.assertEqual(receipt["baseline"]["revision"], 1)
        self.assertEqual(receipt["comparison"]["status"], "PASS")
        self.assertEqual(receipt["current"]["sha256"], hashlib.sha256(self.current.read_bytes()).hexdigest())
        for name, digest in receipt["artifacts"].items():
            self.assertEqual(hashlib.sha256((out/name).read_bytes()).hexdigest(), digest)
        self.assertIn("blueprint.svg", receipt["artifacts"])
        self.assertIn("comparison.md", receipt["artifacts"])

    def test_no_baseline(self):
        r, out = self.run_cli()
        self.assertEqual(r.returncode, 0, r.stderr)
        receipt = json.loads((out / "receipt.json").read_text())
        self.assertEqual(receipt["comparison"]["status"], "NOT_RUN")
        self.assertNotIn("baseline", receipt)
        self.assertFalse((out/"comparison.json").exists())

    def test_incomparable_scope(self):
        doc = json.loads(self.baseline.read_text())
        doc["scope"]["coverage"] = "partial"
        p = self.work / "partial.json"
        p.write_text(json.dumps(doc))
        r, out = self.run_cli("--baseline", p)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(json.loads((out/"receipt.json").read_text())["comparison"]["status"], "NOT_COMPARABLE")

    def test_bad_current_and_baseline_fail_before_artifacts(self):
        doc = json.loads(self.baseline.read_text())
        doc["relationships"][0]["network_id"] = "missing_network"
        p = self.work/"invalid.json"
        p.write_text(json.dumps(doc))
        for args, current in (((), p), (("--baseline", p), self.current)):
            with self.subTest(current=current):
                r, out = self.run_cli(*args, current=current)
                self.assertNotEqual(r.returncode, 0)
                self.assertFalse(out.exists())

    @unittest.skipUnless(shutil.which("git"), "git required for checkout provenance fixture")
    def test_exact_checkout_and_event_sha(self):
        repo = self.work / "fixture-repo"
        (repo/"scripts").mkdir(parents=True)
        (repo/"canonical_model").mkdir()
        for name in ("collect_blueprint_evidence.py", "compare_blueprints.py",
                     "render_blueprint.py", "validate_blueprint.py"):
            shutil.copy(ROOT/"scripts"/name, repo/"scripts"/name)
        shutil.copy(ROOT/"canonical_model/observation-profile.v1.json",
                    repo/"canonical_model/observation-profile.v1.json")
        def git(*args):
            return subprocess.run(["git", "-C", str(repo), *args], check=True,
                                  capture_output=True, text=True).stdout.strip()
        git("init")
        git("add", ".")
        git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
            "commit", "-m", "synthetic checkout")
        head = git("rev-parse", "HEAD")
        def run(expected, name):
            return subprocess.run([sys.executable, str(repo/"scripts/collect_blueprint_evidence.py"),
                                   str(self.current), "--require-checkout", "--output-dir",
                                   str(self.work/name)], capture_output=True, text=True,
                                  env={**os.environ, "GITHUB_SHA": expected})
        result = run(head, "verified")
        self.assertEqual(result.returncode, 0, result.stderr)
        receipt = json.loads((self.work/"verified/receipt.json").read_text())
        self.assertEqual(receipt["checkout"]["sha"], head)
        self.assertEqual(receipt["checkout"]["status"], "PASS")
        self.assertNotEqual(run("0"*40, "incorrect").returncode, 0)
        self.assertFalse((self.work/"incorrect").exists())
        source = repo/"scripts/validate_blueprint.py"
        source.write_text(source.read_text()+"\n")
        self.assertNotEqual(run(head, "dirty").returncode, 0)
        self.assertFalse((self.work/"dirty").exists())

    def test_existing_output_not_overwritten(self):
        r, out = self.run_cli()
        self.assertEqual(r.returncode, 0, r.stderr)
        original = (out/"receipt.json").read_bytes()
        r, _ = self.run_cli("--baseline", self.baseline)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual((out/"receipt.json").read_bytes(), original)


if __name__ == "__main__":
    unittest.main()
