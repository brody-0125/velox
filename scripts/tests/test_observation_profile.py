import copy
import importlib.util
import json
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "validate_observation_profile.py"
spec = importlib.util.spec_from_file_location("observation_profile", SCRIPT)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class ProfileTest(unittest.TestCase):
    def setUp(self):
        self.profile = json.loads(module.PROFILE.read_text(encoding="utf-8"))

    def test_checked_in_profile(self):
        self.assertEqual(module.validate(self.profile), [])
        counts = {kind: sum(x["source"]["kind"] == kind for x in self.profile["observations"])
                  for kind in ("local_registry", "vss_4_2", "velox_profile")}
        self.assertEqual(counts, {"local_registry": 8, "vss_4_2": 6, "velox_profile": 4})

    def test_duplicate_and_missing_domain(self):
        self.profile["observations"].append(copy.deepcopy(self.profile["observations"][0]))
        self.assertTrue(any("duplicate" in x for x in module.validate(self.profile)))
        self.profile["observations"] = [x for x in self.profile["observations"]
                                        if x["domain"] != "quality"]
        self.assertIn("missing domain coverage", module.validate(self.profile))

    def test_declared_not_claimed_as_live(self):
        row = next(x for x in self.profile["observations"] if x["source"]["kind"] == "vss_4_2")
        row["vehicle_availability"] = "verified"
        row["implementation"] = "numeric_v1"
        self.assertIn(f"{row['key']}: inconsistent VSS evidence", module.validate(self.profile))

    def test_reject_unknown_fields_and_malformed_type(self):
        p = copy.deepcopy(self.profile)
        p["observations"][0]["unknown"] = True
        self.assertIn("invalid observation fields", module.validate(p))
        self.profile["observations"][0]["value_type"] = []
        self.assertTrue(module.validate(self.profile))

    def test_registry_and_projection_compatibility(self):
        existing = [x for x in self.profile["observations"] if x["implementation"] == "numeric_v1"]
        registry = {"signal_registry_version": self.profile["runtime_registry_version"],
                    "signals": [{"canon_signal": x["key"], "value_type": x["value_type"],
                                 "unit": x["unit"]} for x in existing]}
        projection = {"signal_registry_version": registry["signal_registry_version"],
                      "vss_release": self.profile["vss_release"],
                      "mappings": [{"canon_signal": x["key"]} for x in existing[:2]]}
        self.assertEqual(module.validate(self.profile, registry, projection), [])
        registry["signals"][0]["unit"] = "unrelated"
        self.assertIn("registry inventory/type/unit mismatch", module.validate(self.profile, registry))
        registry["signal_registry_version"] = "0.0"
        self.assertIn("registry version mismatch", module.validate(self.profile, registry))
        projection["mappings"].append(projection["mappings"][0])
        self.assertIn("projection count mismatch", module.validate(self.profile, projection=projection))

    def test_stable_diagnostics(self):
        self.profile["observations"][0]["vehicle_availability"] = "confirmed"
        self.profile["observations"][1]["unit"] = ""
        before = module.validate(self.profile)
        self.profile["observations"].reverse()
        self.assertEqual(module.validate(self.profile), before)


if __name__ == "__main__":
    unittest.main()
