import copy
import importlib.util
import pathlib
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("validate_blueprint", ROOT / "scripts/validate_blueprint.py")
MODULE = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MODULE)


class BlueprintTests(unittest.TestCase):
    def setUp(self):
        self.profile = MODULE.read_json(MODULE.PROFILE)
        self.doc = MODULE.read_json(ROOT / "blueprints/examples/reference-v1.json")

    def errors(self):
        return MODULE.validate(self.doc, self.profile)

    def test_committed_examples(self):
        for file in sorted((ROOT / "blueprints/examples").glob("*.json")):
            self.assertEqual(MODULE.validate(MODULE.read_json(file), self.profile), [])

    def test_duplicate_component(self):
        self.doc["components"].append(copy.deepcopy(self.doc["components"][0]))
        self.assertTrue(any("duplicate id" in e for e in self.errors()))

    def test_graph_endpoint(self):
        self.doc["relationships"][0]["network_id"] = "missing_network"
        self.assertTrue(any("dangling" in e for e in self.errors()))

    def test_catalog_reference(self):
        self.doc["capabilities"][0]["semantic_key"] = "missing_key"
        self.doc["catalog"]["registry_version"] = "0.0"
        self.assertTrue(any("unknown semantic" in e for e in self.errors()))
        self.assertTrue(any("revision mismatch" in e for e in self.errors()))

    def test_catalog_revisions_require_nonblank_strings(self):
        original_doc, original_profile = copy.deepcopy(self.doc), copy.deepcopy(self.profile)
        for value in (None, "", "  ", 1, False, []):
            with self.subTest(value=value):
                self.doc, self.profile = copy.deepcopy(original_doc), copy.deepcopy(original_profile)
                for field in ("profile_version", "registry_version", "vss_release"):
                    self.doc["catalog"][field] = value
                for field in ("profile_version", "runtime_registry_version", "vss_release"):
                    self.profile[field] = value
                self.assertTrue(any("nonblank strings" in e for e in self.errors()))
        self.doc, self.profile = copy.deepcopy(original_doc), copy.deepcopy(original_profile)
        for field in ("profile_version", "runtime_registry_version", "vss_release"):
            del self.profile[field]
        for field in self.doc["catalog"]:
            self.doc["catalog"][field] = None
        self.assertTrue(any("nonblank strings" in e for e in self.errors()))

    def test_evidence_promotion(self):
        self.doc["capabilities"][0]["status"] = "verified"
        self.assertTrue(any("promotion" in e for e in self.errors()))

    def test_unknown_is_not_supported(self):
        self.doc["capabilities"][0]["status"] = "unknown"
        self.doc["capabilities"][0]["evidence_id"] = None
        self.assertTrue(any("cannot establish" in e for e in self.errors()))

    def test_extra_fields_rejected(self):
        self.doc["relationships"][0]["unexpected"] = "value"
        self.assertTrue(any("invalid fields" in e for e in self.errors()))

    def test_non_synthetic_scope(self):
        self.doc["scope"]["classification"] = "production"
        self.assertTrue(any("only synthetic" in e for e in self.errors()))

    def test_duplicate_json_keys(self):
        with tempfile.TemporaryDirectory() as d:
            p = pathlib.Path(d) / "invalid.json"
            p.write_text('{"scope": 1, "scope": 2}', encoding="utf-8")
            with self.assertRaises(ValueError):
                MODULE.read_json(p)

    def test_malformed_scalar_fields(self):
        self.doc["relationships"][0]["component_id"] = []
        self.doc["capabilities"][0]["status"] = {}
        self.assertTrue(self.errors())

    def test_diagnostics_deterministic(self):
        self.doc["components"][0]["role"] = "invalid"
        self.doc["capabilities"][0]["semantic_key"] = "missing"
        self.assertEqual(self.errors(), sorted(self.errors()))


if __name__ == "__main__":
    unittest.main()
