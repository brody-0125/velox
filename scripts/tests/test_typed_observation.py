import copy
import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "validate_typed_observation.py"
SPEC = importlib.util.spec_from_file_location("typed_observation", SCRIPT)
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class TypedObservationTest(unittest.TestCase):
    def setUp(self):
        self.schema = MODULE.decode(MODULE.SCHEMA.read_text(encoding="utf-8"))
        self.entries = MODULE.validate_schema(self.schema)

    def record(self, key, value, state="present"):
        return {"schema_version": "2.0", "key": key, "state": state, "value": value}

    def check(self, key, value, state="present"):
        record = self.record(key, value, state)
        self.assertEqual(MODULE.decode(MODULE.encode(record, self.entries)), record)

    def rejects(self, key, value, state="present"):
        with self.assertRaises(ValueError):
            MODULE.validate_record(self.record(key, value, state), self.entries)

    def test_checked_in_fixture_and_cli(self):
        lines = MODULE.FIXTURE.read_text(encoding="utf-8").splitlines()
        for line in lines:
            record = MODULE.decode(line)
            self.check(record["key"], record["value"], record["state"])
        result = subprocess.run([sys.executable, str(SCRIPT)], check=True, capture_output=True, text=True)
        self.assertIn(f"validated {len(lines)} synthetic v2 records", result.stdout)

    def test_boolean_presence(self):
        for value in (True, False):
            self.check("fixture_source_available", value)
        self.check("fixture_source_available", None, "missing")
        for value in (0, 1, "false", None):
            self.rejects("fixture_source_available", value)

    def test_uint64_exact_boundaries(self):
        for value in ("0", "9007199254740993", "18446744073709551615"):
            self.check("fixture_pending_count", value)
        for value in ("-1", "-0", "00", "+1", "1e3", " 1", "18446744073709551616",
                      9007199254740993, 1.0, True):
            self.rejects("fixture_pending_count", value)

    def test_int64_exact_boundaries(self):
        for value in ("0", "-9223372036854775808", "9223372036854775807", "-9007199254740993"):
            self.check("fixture_balance", value)
        for value in ("-9223372036854775809", "9223372036854775808", "-00", 1):
            self.rejects("fixture_balance", value)

    def test_unknown_enum_is_not_valid_default(self):
        for value in ("nominal", "degraded"):
            self.check("fixture_quality", value)
        self.rejects("fixture_quality", "future")
        self.rejects("fixture_quality", 77)
        self.check("fixture_quality", None, "unsupported")

    def test_finite_range_and_bool_are_distinct(self):
        for value in (-50.0, 0, 21.5, 100.0):
            self.check("fixture_temperature", value)
        for value in (True, "21.5", -50.1, 100.1, float("nan"), float("inf"), float("-inf"),
                      9007199254740993):
            self.rejects("fixture_temperature", value)

    def test_no_valid_placeholder_for_non_present_state(self):
        for state in MODULE.NON_PRESENT:
            self.check("fixture_temperature", None, state)
            self.rejects("fixture_temperature", 0, state)
        self.rejects("fixture_temperature", None)
        self.rejects("fixture_temperature", None, "unknown")

    def test_unknown_key_version_and_fields(self):
        self.rejects("fixture_nonexistent", False)
        for field in ("schema_version", "key", "state", "value"):
            r = self.record("fixture_source_available", False)
            del r[field]
            with self.assertRaises(ValueError):
                MODULE.validate_record(r, self.entries)
        r = self.record("fixture_source_available", False)
        r["schema_version"] = "3.0"
        with self.assertRaises(ValueError):
            MODULE.validate_record(r, self.entries)
        r["schema_version"] = "2.0"
        r["new_field"] = 1
        with self.assertRaises(ValueError):
            MODULE.validate_record(r, self.entries)

    def test_json_rejects_duplicate_keys_and_nonfinite(self):
        for text in ('{"value":0,"value":false}', '{"value":NaN}', '{"value":Infinity}'):
            with self.assertRaises(ValueError):
                MODULE.decode(text)

    def test_schema_rejects_ambiguous_declaration(self):
        for spec in ({"value_type": "enum", "unit": "1", "allowed_values": ["x", "x"]},
                     {"value_type": "float64", "unit": "1", "valid_range": [2, 1]},
                     {"value_type": "bool", "unit": "1", "allowed_values": [False]},
                     {"value_type": "unknown", "unit": "1"}):
            schema = copy.deepcopy(self.schema)
            schema["observations"]["fixture_new"] = spec
            with self.assertRaises(ValueError):
                MODULE.validate_schema(schema)

    def test_v1_record_is_not_v2(self):
        with self.assertRaises(ValueError):
            MODULE.validate_record({"signal_id": 101, "value": 1.0, "quality": 0}, self.entries)

    def test_cli_rejects_bad_line(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "invalid.jsonl"
            path.write_text(json.dumps(self.record("fixture_source_available", 0)) + "\n", encoding="utf-8")
            result = subprocess.run([sys.executable, str(SCRIPT), "--input", str(path)],
                                    capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("line 1", result.stderr)


if __name__ == "__main__":
    unittest.main()
