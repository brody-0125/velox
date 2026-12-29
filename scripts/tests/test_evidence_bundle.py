import copy
import gzip
import importlib.util
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "package_audit_bundle.py"
SPEC = importlib.util.spec_from_file_location("package_audit_bundle", SCRIPT)
bundle = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(bundle)


class EvidenceBundleTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.log = self.root / "observation.txt"
        self.log.write_text("synthetic observation\n")
        self.inventory = self.root / "dependencies.json"
        self.inventory.write_text('{"format":"synthetic-inventory"}\n')
        self.sources = [self.log, self.inventory]
        self.metadata = {
            "checks": [
                {
                    "id": "check-target",
                    "requirements": ["req-platform", "req-replay"],
                    "gates": ["review-local"],
                    "files": [],
                    "status": "unknown",
                    "reason": "No target hardware was available",
                },
                {
                    "id": "check-replay",
                    "requirements": ["req-replay"],
                    "gates": ["review-local", "review-test"],
                    "files": [self.log.name],
                    "status": "recorded",
                    "reason": None,
                },
            ],
            "build": {
                "source_revision": "synthetic-example",
                "toolchain": "Python standard library",
                "dependency_inventory": self.inventory.name,
            },
            "retention": {"policy_reference": None, "retain_until": None},
            "correction": None,
        }
        self.archive = self.root / "evidence.tgz"

    def call_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(SCRIPT), *map(str, args)],
            text=True,
            capture_output=True,
            timeout=10,
        )

    def rewrite(self, updates=None, extra=()):
        updates = updates or {}
        out = self.root / "modified.tgz"
        with tarfile.open(self.archive, "r:gz") as source:
            with gzip.open(out, "wb") as target:
                with tarfile.open(fileobj=target, mode="w") as archive:
                    for original in source:
                        data = updates.get(original.name)
                        if data is None:
                            data = source.extractfile(original).read()
                        info = tarfile.TarInfo(original.name)
                        info.size = len(data)
                        archive.addfile(info, io.BytesIO(data))
                    for info, data in extra:
                        archive.addfile(info, io.BytesIO(data))
        return out

    def test_pre_rename_generation_stays_verifiable(self):
        from unittest.mock import patch
        with patch.object(bundle, "SCOPE", bundle.LEGACY_SCOPE):
            bundle.package(self.archive, self.sources, self.metadata)
        self.assertEqual(bundle.verify(self.archive)["scope"], bundle.LEGACY_SCOPE)

    def test_v2_cli_roundtrip_determinism_and_reverse_index(self):
        descriptor = self.root / "metadata.json"
        descriptor.write_text(json.dumps(self.metadata))
        result = self.call_cli("--out", self.archive, "--metadata", descriptor, *self.sources)
        self.assertEqual(result.returncode, 0, result.stderr)
        manifest = bundle.verify(self.archive)
        self.assertEqual(manifest["review_status"], "HOLD")
        self.assertFalse(manifest["regulatory_submission"])
        self.assertEqual(
            manifest["trace_index"],
            {
                "requirements": {
                    "req-replay": ["check-replay", "check-target"],
                    "req-platform": ["check-target"],
                },
                "gates": {
                    "review-local": ["check-replay", "check-target"],
                    "review-test": ["check-replay"],
                },
                "files": {"observation.txt": ["check-replay"]},
            },
        )
        self.assertEqual(manifest["metadata"]["checks"][1]["status"], "unknown")
        self.assertEqual(manifest["metadata"]["retention"]["retain_until"], None)
        result = self.call_cli("--verify", self.archive, "--expected-generation", manifest["generation_id"])
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout), {
            "schema_version": 2, "generation_id": manifest["generation_id"],
            "integrity": "verified", "review_status": "HOLD",
        })
        reordered = copy.deepcopy(self.metadata)
        reordered["checks"].reverse()
        for check in reordered["checks"]:
            check["gates"].reverse()
            check["requirements"].reverse()
        duplicate = self.root / "same.tgz"
        other_manifest = bundle.package(duplicate, reversed(self.sources), reordered)
        self.assertEqual(manifest, other_manifest)
        self.assertEqual(self.archive.read_bytes(), duplicate.read_bytes())
        self.assertEqual(self.call_cli("--out", self.archive, "--metadata", descriptor, *self.sources).returncode, 2)
        self.assertEqual(self.call_cli("--verify", self.archive, "--expected-generation", "0" * 64).returncode, 2)

    def test_v1_cli_still_packages_and_verifies(self):
        result = self.call_cli("--out", self.archive, *self.sources)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(bundle.verify(self.archive)["schema_version"], 1)
        result = self.call_cli("--verify", self.archive)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIsNone(json.loads(result.stdout)["generation_id"])

    def test_rejects_tampered_payload_and_untrusted_trace_index(self):
        manifest = bundle.package(self.archive, self.sources, self.metadata)
        with self.assertRaisesRegex(ValueError, "manifest does not match"):
            bundle.verify(self.rewrite({self.log.name: b"changed observation\n"}))
        manifest["trace_index"]["requirements"]["req-replay"].pop()
        with self.assertRaisesRegex(ValueError, "manifest does not match"):
            bundle.verify(self.rewrite({"manifest.json": json.dumps(manifest).encode()}))
        duplicate = tarfile.TarInfo(self.log.name)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            bundle.verify(self.rewrite(extra=[(duplicate, b"")]))
        link = tarfile.TarInfo("link")
        link.type = tarfile.SYMTYPE
        link.linkname = self.log.name
        with self.assertRaisesRegex(ValueError, "member type"):
            bundle.verify(self.rewrite(extra=[(link, b"")]))

    def test_rejects_missing_dangling_and_duplicate_links(self):
        cases = [
            (0, "reason", None, "unknown"),
            (1, "files", [], "requires evidence"),
            (1, "files", ["missing"], "dangling"),
            (1, "files", [self.log.name, self.log.name], "duplicate"),
            (1, "id", "check-target", "duplicate check"),
            (1, "requirements", [], "requires requirement"),
            (1, "gates", [], "requires requirement"),
        ]
        for index, field, value, message in cases:
            with self.subTest(field=field, value=value):
                descriptor = copy.deepcopy(self.metadata)
                descriptor["checks"][index][field] = value
                with self.assertRaisesRegex(ValueError, message):
                    bundle.package(self.archive, self.sources, descriptor)
                self.assertFalse(self.archive.exists())
        loose = self.root / "loose.txt"
        loose.write_text("unlinked")
        with self.assertRaisesRegex(ValueError, "unreferenced"):
            bundle.package(self.archive, [*self.sources, loose], self.metadata)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            bundle.package(self.archive, [*self.sources, self.log], self.metadata)
        self.metadata["build"]["dependency_inventory"] = "missing"
        with self.assertRaisesRegex(ValueError, "dangling dependency"):
            bundle.package(self.archive, self.sources, self.metadata)

    def test_correction_and_retention_are_part_of_generation(self):
        prior_manifest = bundle.package(self.archive, self.sources, self.metadata)
        before = self.archive.read_bytes()
        replacement = self.root / "corrected.tgz"
        self.metadata["retention"] = {
            "policy_reference": "synthetic-policy-example", "retain_until": "2030-01-01",
        }
        self.metadata["correction"] = {
            "supersedes": prior_manifest["generation_id"],
            "reason": "Record synthetic retention label",
        }
        with self.assertRaisesRegex(ValueError, "requires predecessor"):
            bundle.package(replacement, self.sources, self.metadata)
        new = bundle.package(replacement, self.sources, self.metadata, previous=self.archive)
        self.assertNotEqual(new["generation_id"], prior_manifest["generation_id"])
        self.assertEqual(self.archive.read_bytes(), before)
        self.assertEqual(bundle.verify(replacement, previous=self.archive), new)
        with self.assertRaisesRegex(ValueError, "requires predecessor"):
            bundle.verify(replacement)
        with self.assertRaisesRegex(ValueError, "predecessor generation"):
            bundle.verify(replacement, previous=replacement)
        self.metadata["retention"]["retain_until"] = None
        with self.assertRaisesRegex(ValueError, "retain-until"):
            bundle.package(self.root / "bad.tgz", self.sources, self.metadata, previous=self.archive)

    def test_rejects_duplicate_json_keys_at_cli(self):
        descriptor = self.root / "metadata.json"
        descriptor.write_text('{"checks":[],"checks":[]}')
        result = self.call_cli("--out", self.archive, "--metadata", descriptor, *self.sources)
        self.assertEqual(result.returncode, 2)
        self.assertIn("duplicate JSON key", result.stderr)
        self.assertFalse(self.archive.exists())


if __name__ == "__main__":
    unittest.main()
