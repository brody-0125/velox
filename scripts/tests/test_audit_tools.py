import copy
import hashlib
import importlib.util
import json
from pathlib import Path
import tarfile
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
def load(script):
    spec=importlib.util.spec_from_file_location(script,ROOT/"scripts"/(script+".py"))
    module=importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

gate=load("evaluate_canary_gate")
bundle=load("package_audit_bundle")
hil=load("collect_hil_report")

class AuditTest(unittest.TestCase):
    def setUp(self):
        self.matrix=json.loads((ROOT/"release/examples/campaign_vehicle_matrix.json").read_text())
    def test_gate_requires_observation_and_never_mutates(self):
        old=copy.deepcopy(self.matrix)
        self.assertEqual(gate.evaluate(self.matrix)["decision"],"ELIGIBLE_FOR_REVIEW")
        self.assertEqual(self.matrix,old)
        self.matrix["rings"][0]["metrics"].pop("observed_units")
        self.assertEqual(gate.evaluate(self.matrix)["decision"],"HOLD")
    def test_missing_zero_and_negative_not_healthy(self):
        for m in ({"observed_units":0}, {"observed_units":-1}, {"received_frames":0,"dropped_frames":0}, {"window_seconds":1}):
            matrix=copy.deepcopy(self.matrix);matrix["rings"][0]["metrics"].update(m)
            self.assertEqual(gate.evaluate(matrix)["decision"],"HOLD")
    def test_failure_and_ambiguous_ring(self):
        self.matrix["rings"][0]["metrics"]["crashed_units"]=1
        self.assertEqual(gate.evaluate(self.matrix)["decision"],"ABORT_REVIEW")
        self.matrix["rings"][1]["status"]="EVALUATING"
        self.assertEqual(gate.evaluate(self.matrix)["decision"],"HOLD")
    def test_hil_inventory_never_fabricates_verdict(self):
        template=json.loads((ROOT/"release/examples/hil-report-template.json").read_text())
        with tempfile.TemporaryDirectory() as td:
            root=Path(td);(root/"shm_01.log").write_text("synthetic test of inventory only")
            r=hil.collect(template,root)
            self.assertEqual(r["exit_gate"],"HOLD")
            self.assertEqual(r["counts"],{"listed":16,"provided_unreviewed":1})
            self.assertEqual(r["results"][0]["status"],"PROVIDED_UNREVIEWED")
            self.assertEqual(r["results"][1]["status"],"NOT_PROVIDED")
            self.assertEqual(template["results"][0]["status"],"NOT_RUN")
            template["results"][0]["status"]="PASS"
            with self.assertRaises(ValueError):hil.collect(template,root)
    def test_bundle_exact_hash_repeatable_no_overwrite(self):
        with tempfile.TemporaryDirectory() as td:
            root=Path(td);source=root/"observed.txt";source.write_text("actual synthetic evidence\n")
            a=root/"a.tgz";b=root/"b.tgz"
            m=bundle.package(a,[source]);bundle.package(b,[source])
            self.assertEqual(a.read_bytes(),b.read_bytes())
            self.assertEqual(m["files"][0]["sha256"],hashlib.sha256(source.read_bytes()).hexdigest())
            self.assertFalse(m["regulatory_submission"])
            with tarfile.open(a) as z:
                self.assertEqual(z.extractfile("observed.txt").read(),source.read_bytes())
                self.assertEqual(json.load(z.extractfile("manifest.json")),m)
            with self.assertRaises(FileExistsError):bundle.package(a,[source])
            link=root/"link";link.symlink_to(source)
            with self.assertRaises(ValueError):bundle.package(root/"c.tgz",[link])

if __name__ == "__main__":
    unittest.main()
