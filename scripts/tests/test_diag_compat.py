import copy
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
from check_diag_compat import check_record, compare, load, parse

MANIFEST = SCRIPTS.parent / "contracts" / "local-diag-observation.v1.json"
OLD_OBSERVATION = {
    "kind": "canonical_observation",
    "canon_signal": "vehicle_speed_mps",
    "signal_id": 101,
    "frame_seq": 1,
    "ingest_boot_ns": 100,
    "ingest_age_ns": 12,
    "signal_quality": "OK",
    "value": 10.0,
    "time_trusted": False,
    "reported_overruns": 0,
    "transport_mode": "listen_only",
}
NEW_OBSERVATION = OLD_OBSERVATION | {"observer_label": "fixture-v1.1"}


class DiagCompatibilityTests(unittest.TestCase):
    def setUp(self):
        self.old = load(MANIFEST)
        self.new = copy.deepcopy(self.old)
        self.new["version"]["minor"] = 1
        self.new["optional_fields"]["observer_label"] = "string"

    def test_fixture_readers_in_both_directions(self):
        self.assertTrue(compare(self.old, self.new)["schema_compatible"])
        self.assertEqual(check_record(NEW_OBSERVATION, self.new, self.old), OLD_OBSERVATION)
        self.assertEqual(check_record(OLD_OBSERVATION, self.old, self.new), OLD_OBSERVATION)
        self.assertEqual(check_record(NEW_OBSERVATION, self.new, self.new), NEW_OBSERVATION)
        self.assertEqual(check_record(OLD_OBSERVATION, self.new, self.new), OLD_OBSERVATION)

    def test_breaking_schema_changes_fail_closed(self):
        cases = []
        retyped = copy.deepcopy(self.new)
        retyped["required_fields"]["frame_seq"] = "string"
        cases.append((self.old, retyped, "required_fields_changed"))
        required = copy.deepcopy(self.new)
        required["required_fields"]["observer_label"] = required["optional_fields"].pop("observer_label")
        cases.append((self.old, required, "required_fields_changed"))
        removed = copy.deepcopy(self.new)
        removed["version"]["minor"] = 2
        del removed["optional_fields"]["observer_label"]
        cases.append((self.new, removed, "existing_optional_field_changed"))
        major = copy.deepcopy(self.new)
        major["version"] = {"major": 2, "minor": 0}
        cases.append((self.old, major, "major_version_mismatch"))
        stale = copy.deepcopy(self.new)
        stale["version"]["minor"] = 0
        cases.append((self.old, stale, "minor_version_not_incremented"))
        cases.append((self.new, self.old, "minor_version_regressed"))
        for old, new, reason in cases:
            with self.subTest(reason=reason):
                result = compare(old, new)
                self.assertFalse(result["schema_compatible"])
                self.assertIn(reason, result["schema_issues"])

    def test_declared_timing_and_grade_require_external_evidence(self):
        self.new["timing"]["delivery_deadline"] = "declared_5ms"
        self.new["grade"] = "changed_grade_fixture"
        result = compare(self.old, self.new)
        self.assertTrue(result["schema_compatible"])
        self.assertEqual(result["requires_external_evidence_for"], ["timing", "grade"])
        self.assertFalse(result["consumer_qualified"])

    def test_record_validation(self):
        for record in (
            OLD_OBSERVATION | {"frame_seq": False},
            OLD_OBSERVATION | {"value": float("inf")},
            OLD_OBSERVATION | {"signal_quality": "STALE"},
            OLD_OBSERVATION | {"value": None},
            OLD_OBSERVATION | {"unexpected": True},
        ):
            with self.subTest(record=record), self.assertRaises(ValueError):
                check_record(record, self.old, self.old)
        with self.assertRaises(ValueError):
            check_record(NEW_OBSERVATION | {"observer_label": None}, self.new, self.old)
        with self.assertRaises(ValueError):
            check_record({k: v for k, v in OLD_OBSERVATION.items() if k != "value"}, self.old, self.old)
        with self.assertRaises(ValueError):
            parse('{"frame_seq": 1, "frame_seq": 2}')
        with self.assertRaises(ValueError):
            parse('{"value": NaN}')

    def test_cli_checks_compatibility_before_opening_jsonl(self):
        script = [sys.executable, str(SCRIPTS / "check_diag_compat.py")]
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            candidate = root / "candidate.json"
            sample = root / "sample.jsonl"
            candidate.write_text(json.dumps(self.new), encoding="utf-8")
            sample.write_text(json.dumps(NEW_OBSERVATION) + "\n", encoding="utf-8")
            def run():
                return subprocess.run(
                    [*script, "read", str(candidate), str(MANIFEST), str(sample)],
                    text=True, capture_output=True, check=False,
                )

            result = run()
            self.assertEqual(result.returncode, 0, result.stderr)
            payload = json.loads(result.stdout)
            self.assertEqual(payload["records_read"], 1)
            self.assertFalse(payload["consumer_qualified"])

            sample.unlink()
            self.new["grade"] = "changed_grade_fixture"
            candidate.write_text(json.dumps(self.new), encoding="utf-8")
            result = run()
            self.assertEqual(result.returncode, 3, result.stderr)
            self.assertNotIn("records_read", json.loads(result.stdout))

            self.new["version"]["major"] = 2
            candidate.write_text(json.dumps(self.new), encoding="utf-8")
            result = run()
            self.assertEqual(result.returncode, 2, result.stderr)
            self.assertIn("major_version_mismatch", json.loads(result.stdout)["schema_issues"])


if __name__ == "__main__":
    unittest.main()
