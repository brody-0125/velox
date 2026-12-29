import copy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
from compare_blueprints import compare, to_markdown  # noqa: E402
from validate_blueprint import PROFILE, read_json  # noqa: E402

FIRST = ROOT / "blueprints/examples/reference-v1.json"
SECOND = ROOT / "blueprints/examples/reference-v2.json"
CLI = ROOT / "scripts/compare_blueprints.py"


class CompareTests(unittest.TestCase):
    def setUp(self):
        self.before = read_json(FIRST)
        self.after = copy.deepcopy(self.before)
        self.after["revision"] += 1
        self.profile = read_json(PROFILE)
        self.after_profile = copy.deepcopy(self.profile)

    def compare(self, aliases=None):
        return compare(self.before, self.after, self.profile, self.after_profile, aliases)

    def find(self, report, entity, record_id):
        return next(row for row in report["changes"] if row["entity"] == entity and any(
            side and side["record"]["id"] == record_id for side in (row["before"], row["after"])))

    def test_identical_declarations(self):
        self.assertEqual(self.compare()["changes"], [])

    def test_committed_revisions_and_unknown_availability(self):
        self.after = read_json(SECOND)
        report = self.compare()
        self.assertEqual(self.find(report, "components", "maintenance_source")["change"], "added_declaration")
        row = self.find(report, "capabilities", "service_distance")
        self.assertEqual(row["change"], "added_declaration")
        self.assertEqual(row["after"]["record"]["availability"], "unknown")
        self.assertEqual(row["after"]["semantic"]["implementation"], "not_implemented")
        self.assertEqual(row["after"]["semantic"]["vehicle_availability"], "unknown")
        self.assertEqual(row["before_revision"], 1)
        self.assertEqual(row["after_revision"], 2)

    def test_comparable_removal_is_declaration_only(self):
        self.after["capabilities"].clear()
        row = self.find(self.compare(), "capabilities", "ambient")
        self.assertEqual(row["change"], "removed_declaration")
        self.assertIn("declaration missing", row["basis"])

    def test_partial_or_unknown_coverage_prevents_removal(self):
        self.after["capabilities"].clear()
        for coverage in ("partial", "unknown"):
            with self.subTest(coverage=coverage):
                self.after["scope"]["coverage"] = coverage
                self.assertEqual(self.find(self.compare(), "capabilities", "ambient")["change"],
                                 "unknown_coverage")
        self.after["scope"]["coverage"] = "complete"
        self.before["scope"]["coverage"] = "partial"
        self.assertEqual(self.find(self.compare(), "capabilities", "ambient")["change"], "unknown_coverage")

    def test_unknown_previous_availability_prevents_removal(self):
        self.before["capabilities"][0].update(availability="unknown", status="unknown", evidence_id=None)
        self.after["capabilities"].clear()
        row = self.find(self.compare(), "capabilities", "ambient")
        self.assertEqual(row["change"], "unknown_coverage")

    def test_different_scope_is_not_comparable(self):
        self.after["scope"]["configuration"] = "another_synthetic_configuration"
        self.after["components"][0]["label"] = "Changed source"
        self.after["capabilities"].clear()
        report = self.compare()
        self.assertFalse(report["comparison"]["same_scope"])
        self.assertEqual(self.find(report, "components", "environment_source")["change"], "non_comparable")
        self.assertEqual(self.find(report, "capabilities", "ambient")["change"], "unknown_coverage")

    def test_evidence_is_independent_of_availability(self):
        self.after["evidence"][0]["reference"] = "synthetic-revision-two"
        self.after["capabilities"][0]["availability"] = "unsupported"
        row = self.find(self.compare(), "capabilities", "ambient")
        self.assertIn("evidence_change", row["facets"])
        self.assertIn("declared_availability_change", row["facets"])
        self.assertNotIn("implementation_change", row["facets"])

    def test_independently_versioned_profiles_detect_type_unit_and_implementation(self):
        self.after["catalog"]["profile_version"] = "1.1"
        self.after_profile["profile_version"] = "1.1"
        self.after_profile["observations"][0].update(value_type="float64", unit="kelvin",
                                                    implementation="synthetic_replay_candidate")
        row = self.find(self.compare(), "capabilities", "ambient")
        self.assertIn("type_or_unit_change", row["facets"])
        self.assertIn("implementation_change", row["facets"])
        self.assertNotIn("declared_availability_change", row["facets"])

    def test_same_catalog_revision_still_reports_drift(self):
        self.after_profile["observations"][0]["unit"] = "kelvin"
        row = self.find(self.compare(), "capabilities", "ambient")
        self.assertIn("type_or_unit_change", row["facets"])

    def test_semantic_rename_requires_explicit_review(self):
        self.after_profile["observations"][0]["key"] = "air_temperature"
        self.after["capabilities"][0].update(id="ambient_new", semantic_key="air_temperature")
        report = self.compare()
        self.assertEqual(self.find(report, "capabilities", "ambient")["change"], "removed_declaration")
        aliases = {"schema_version": "1.0", "aliases": [
            {"kind": "semantic_keys", "before": "ambient_air_temperature", "after": "air_temperature",
             "review_reference": "synthetic-review-1"}]}
        row = self.find(self.compare(aliases), "capabilities", "ambient")
        self.assertIn("reviewed_rename", row["facets"])
        self.assertEqual(row["reviewed_aliases"][0]["review_reference"], "synthetic-review-1")
        self.assertEqual(row["change"], "changed_declaration")

    def test_component_alias_preserves_logical_endpoint(self):
        self.after["components"][0]["id"] = "environment_source_new"
        self.after["relationships"][0].update(id="source_link_new", component_id="environment_source_new")
        self.after["capabilities"][0].update(id="ambient_new", component_id="environment_source_new")
        aliases = {"schema_version": "1.0", "aliases": [
            {"kind": "components", "before": "environment_source", "after": "environment_source_new",
             "review_reference": "synthetic-review-2"}]}
        report = self.compare(aliases)
        for entity, name in (("components", "environment_source"), ("relationships", "source_link"),
                             ("capabilities", "ambient")):
            row = self.find(report, entity, name)
            self.assertEqual(row["change"], "changed_declaration")
            self.assertIn("reviewed_rename", row["facets"])

    def test_unreviewed_label_change_not_claimed_as_reviewed_rename(self):
        self.after["components"][0]["label"] = "Neutral changed label"
        row = self.find(self.compare(), "components", "environment_source")
        self.assertIn("label_change", row["facets"])
        self.assertNotIn("reviewed_rename", row["facets"])

    def test_invalid_alias_cannot_hide_existing_component(self):
        aliases = {"schema_version": "1.0", "aliases": [
            {"kind": "components", "before": "environment_source", "after": "collector",
             "review_reference": "synthetic-review-3"}]}
        with self.assertRaisesRegex(ValueError, "not an exclusive rename"):
            self.compare(aliases)

    def test_relationship_endpoint_change_detected_by_stable_id(self):
        self.after["networks"].append(
            dict(self.after["networks"][0], id="other_network", label="Second abstract network"))
        self.after["relationships"][0]["network_id"] = "other_network"
        row = self.find(self.compare(), "relationships", "source_link")
        self.assertIn("relationship_change", row["facets"])

    def test_validation_error_is_not_a_comparison(self):
        self.after["capabilities"][0]["component_id"] = "missing"
        with self.assertRaisesRegex(ValueError, "TO-BE invalid blueprint"):
            self.compare()

    def test_duplicate_semantic_keys_rejected(self):
        self.after_profile["observations"].append(copy.deepcopy(self.after_profile["observations"][0]))
        with self.assertRaisesRegex(ValueError, "duplicate semantic profile key"):
            self.compare()

    def test_deterministic_change_order(self):
        self.after = read_json(SECOND)
        first = self.compare()
        self.after["components"].reverse()
        self.after["relationships"].reverse()
        self.after["capabilities"].reverse()
        self.assertEqual(first["changes"], self.compare()["changes"])
        self.assertEqual(self.compare(), self.compare())

    def test_markdown_escapes_untrusted_label(self):
        self.after["components"][0]["label"] = "<script> | [x](example)"
        result = to_markdown(self.compare())
        self.assertIn("&lt;script&gt; &#124; &#91;x&#93;", result)
        self.assertNotIn("<script>", result)

    def test_cli_json_markdown_and_invalid(self):
        with tempfile.TemporaryDirectory() as d:
            json_path = Path(d) / "report.json"
            markdown_path = Path(d) / "report.md"
            cmd = [sys.executable, str(CLI), str(FIRST), str(SECOND)]
            subprocess.run(cmd + ["--output", str(json_path)], check=True)
            subprocess.run(cmd + ["--format", "markdown", "--output", str(markdown_path)], check=True)
            self.assertEqual(json.loads(json_path.read_text())["comparison"]["comparable_presence"], True)
            self.assertIn("Synthetic declarations only", markdown_path.read_text())
            invalid = Path(d) / "invalid.json"
            invalid.write_text("{}")
            result = subprocess.run([sys.executable, str(CLI), str(FIRST), str(invalid)],
                                    capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("TO-BE invalid", result.stderr)
            self.assertEqual(result.stdout, "")

    def test_cli_refuses_input_overwrite(self):
        result = subprocess.run([sys.executable, str(CLI), str(FIRST), str(SECOND), "--output", str(FIRST)],
                                capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("must not overwrite an input", result.stderr)


if __name__ == "__main__":
    unittest.main()
