import copy
from datetime import date
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import image_build as build
import image_evidence as evidence
import image_sbom as sbom
import review_image as review

REVISION = "2" * 40
DIGEST = "4" * 64
STATUS = b"Package: libc6\nArchitecture: amd64\nStatus: install ok installed\nVersion: 2.36-9+deb12u1\n"
LOCK = b"""
[[package]]
name = "velox-runtime"
version = "0.1.0"
[[package]]
name = "velox-vss-adapter"
version = "0.1.0"
[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
[[package]]
name = "not-built"
version = "1.0.0"
"""


def inputs():
    binaries, graphs = {}, {}
    for root, names in build.BINARIES.items():
        compiler = {
            f"{root}@0.1.0": {"source": "workspace", "features": ["aot"] if root == build.RUNTIME else []},
            "serde@1.0.0": {"source": sbom.CRATES_IO, "features": []},
        }
        group = "runtime" if root == build.RUNTIME else "signals"
        graph = build.normal_graph(f"0{root} v0.1.0 (/src/crates/{group}/{root})\n1serde v1.0.0", compiler, root)
        graph["executables"] = {name: build.sha(name.encode()) for name in names}
        graphs[root] = graph
        binaries.update({f"/usr/local/bin/{name}": name.encode() for name in names})
    return ({"schema": 1, "rustc": "rustc 1.100.1 (fixture)", "target": "x86_64-unknown-linux-gnu",
             "profile": "release", "lock_sha256": build.sha(LOCK), "graphs": graphs}, binaries)


class ImageTests(unittest.TestCase):
    def test_only_compiled_normal_dependencies_and_installed_packages(self):
        report, binaries = inputs()
        data, counts = sbom.document(DIGEST, REVISION, "2026-01-01T00:00:00Z", report, LOCK, STATUS, binaries)
        self.assertEqual(counts, {"cargo": 3, "deb": 1, "files": 7, "edges": 2})
        self.assertNotIn(b"not-built", data)
        self.assertIn(b"pkg:deb/debian/libc6", data)
        parsed = json.loads(data)
        ids = {p["SPDXID"] for p in parsed["packages"] + parsed["files"]}
        self.assertEqual(len(ids), 12)
        for relation in parsed["relationships"]:
            self.assertIn(relation["spdxElementId"], ids)
            self.assertIn(relation["relatedSpdxElement"], ids)

    def test_unexpected_target_lock_feature_or_executable_fails_closed(self):
        report, binaries = inputs()
        root = report["graphs"][build.RUNTIME]
        for field in ({"target": "other"}, {"profile": "debug"}, {"lock_sha256": "0" * 64}):
            with self.assertRaises(ValueError):
                sbom.validate_graphs({**report, **field}, LOCK, binaries)
        with self.assertRaises(ValueError):
            sbom.validate_graphs(report, LOCK, {**binaries, "/usr/local/bin/rt_collector": b"changed"})
        for change in ("feature", "source", "edges", "binary", "missing"):
            altered = copy.deepcopy(root)
            if change == "feature":
                altered["packages"][root["root"]]["features"].append("jit")
            if change == "source":
                altered["packages"]["serde@1.0.0"]["source"] = "workspace"
            if change == "edges":
                altered["edges"] = []
            if change == "binary":
                altered["executables"].pop("signal_sentinel")
            if change == "missing":
                altered["packages"].pop("serde@1.0.0")
            with self.subTest(change=change), self.assertRaises(ValueError):
                sbom.validate_graphs({**report, "graphs": {**report["graphs"], build.RUNTIME: altered}},
                                     LOCK, binaries)

    def test_malformed_inventory_cannot_be_silently_skipped(self):
        for damaged in (b"", STATUS + b"\n" + STATUS, STATUS + b"Status: invalid\n", STATUS.replace(b"Version:", b"X:")):
            with self.assertRaises(ValueError):
                sbom.installed(damaged)
        with self.assertRaises(ValueError):
            build.normal_graph("0velox-runtime v0.1.0\n1absent v0.2.0", {"velox-runtime@0.1.0": {}}, build.RUNTIME)
        with self.assertRaises(ValueError):
            evidence.strict(b'{"name":"a","name":"b"}')
        with self.assertRaises(ValueError):
            build.source_hash([("a", b"b"), ("a", b"c")])

    def fixture_doc(self):
        raw = (SCRIPTS.parent / evidence.PIN_FILE).read_bytes()
        hashes = {**evidence.fixture_pins(raw), evidence.IMAGE_PINS: build.sha(raw)}
        return raw, {"files": [
            {"fileName": "." + path, "checksums": [sbom.checksum(digest)]}
            for path, digest in hashes.items()
        ]}

    def test_previous_inventory_uses_exact_original_pin_path(self):
        raw, doc = self.fixture_doc()
        doc["files"][-1]["fileName"] = "." + evidence.LEGACY_PINS
        evidence.check_fixture_inventory(doc, raw, legacy=True)
        with self.assertRaises(ValueError):
            evidence.check_fixture_inventory(doc, raw)

    def test_replay_aot_pins_are_complete_and_use_fixed_paths(self):
        raw, doc = self.fixture_doc()
        evidence.check_fixture_inventory(doc, raw)
        lines = raw.splitlines(keepends=True)
        for changed in [b"", b"".join(lines[1:]), raw + lines[0], raw.replace(b"test-only.pub", b"../other"),
                        raw.replace(b"test-only.pub", b"test-only.sig"), b"z" + raw[1:]]:
            with self.assertRaises(ValueError):
                evidence.fixture_pins(changed)

    def test_replay_aot_inventory_rejects_changed_missing_and_duplicate_hashes(self):
        raw, doc = self.fixture_doc()
        for i in range(len(doc["files"])):
            for action in ("remove", "change", "duplicate-file", "duplicate-digest", "alias"):
                altered = copy.deepcopy(doc)
                entries = altered["files"]
                if action == "remove":
                    entries.pop(i)
                elif action == "change":
                    entries[i]["checksums"][0]["checksumValue"] = "0" * 64
                elif action == "duplicate-file":
                    entries.append(entries[i])
                elif action == "alias":
                    entries.append({"fileName": "./opt/velox/../velox/fixture/test-only.sig"})
                else:
                    entries[i]["checksums"] *= 2
                with self.subTest(index=i, action=action), self.assertRaises(ValueError):
                    evidence.check_fixture_inventory(altered, raw)

    def test_signature_alone_cannot_authorize_changed_native_fixture(self):
        data = {name: build.canonical({"fixture": name}) for name in evidence.NAMES}
        _, doc = self.fixture_doc()
        doc["files"][0]["checksums"][0]["checksumValue"] = "1" * 64
        data["velox.spdx.json"] = build.canonical(doc)
        with TemporaryDirectory() as tmp, self.assertRaisesRegex(ValueError, "fixture inventory differs"):
            evidence.capture(Path(tmp) / "bundle", DIGEST, REVISION, data, {"cargo": 3}, "f" * 64)

    def signed_bundle(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        dest = Path(tmp.name) / "bundle"
        data = {name: build.canonical({"fixture": name}) for name in evidence.NAMES}
        data["velox.spdx.json"] = build.canonical(self.fixture_doc()[1])
        result = evidence.capture(dest, DIGEST, REVISION, data, {"cargo": 3}, "f" * 64)
        return dest, result

    def test_independent_key_pin_image_revision_and_artifacts(self):
        dest, result = self.signed_bundle()
        pin = result["issuer_key_sha256"]
        self.assertFalse(result["deployment_authorized"])
        for digest, revision, key in [("a" * 64, REVISION, pin), (DIGEST, "8" * 40, pin), (DIGEST, REVISION, "b" * 64)]:
            with self.assertRaises(ValueError):
                evidence.verify(dest, digest, revision, key)
        for name in (*evidence.NAMES, "statement.json", "statement.sig"):
            path = dest / name
            original = path.read_bytes()
            path.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
            with self.subTest(name=name), self.assertRaises((ValueError, subprocess.CalledProcessError)):
                evidence.verify(dest, DIGEST, REVISION, pin)
            path.write_bytes(original)

    def test_external_decision_signatures_are_distinct_scoped_and_never_deploy(self):
        dest, result = self.signed_bundle()
        approvals = dest.parent / "decisions"
        approvals.mkdir()
        issuer = result["issuer_key_sha256"]
        pins = {}

        def check(day=date(2026, 3, 1)):
            return review.assess(dest, DIGEST, REVISION, issuer, approvals, pins, day)

        self.assertEqual(check()["offline_review"], "HOLD")
        pins[review.ROLES[0]] = issuer
        with self.assertRaises(ValueError):
            check()
        for role in review.ROLES:
            private = approvals / "fixture-secret"
            public = approvals / (role + ".pem")
            message = approvals / (role + ".json")
            evidence.run("openssl", "genpkey", "-algorithm", "ED25519", "-out", private)
            evidence.run("openssl", "pkey", "-in", private, "-pubout", "-out", public)
            pins[role] = evidence.key_id(public)
            message.write_bytes(build.canonical({"scope": "offline_replay", "role": role,
                "issued_on": "2026-02-01", "expires_on": "2026-03-02", "decision": "accept",
                "statement_sha256": result["statement_sha256"]}))
            evidence.run("openssl", "pkeyutl", "-sign", "-rawin", "-inkey", private,
                         "-in", message, "-out", approvals / (role + ".sig"))
            private.unlink()
        self.assertEqual(check()["offline_review"], "RECORDS_COMPLETE")
        self.assertFalse(check()["deployment_authorized"])
        self.assertEqual(check()["release"], "HOLD")
        with self.assertRaises(ValueError):
            check(date(2026, 3, 2))
        pins[review.ROLES[1]] = pins[review.ROLES[0]]
        with self.assertRaises(ValueError):
            check()
