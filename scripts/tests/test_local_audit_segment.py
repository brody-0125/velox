import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "local_audit_segment.py"


class LocalAuditSegmentTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.source = self.root / "observations.jsonl"
        self.segment = self.root / "audit.jsonl"
        self.source.write_bytes(
            b'{"event":"egress_denied","outcome":"blocked","metadata":{"sample":"test-marker"}}\n'
            b'{"event":"wasm_quarantine_observed","outcome":"observed"}\n{}\n'
        )

    def run_cli(self, *args, code=0):
        result = subprocess.run([sys.executable, str(SCRIPT), *map(str, args)],
                                capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, code, (result.stdout, result.stderr))
        self.assertEqual(result.stderr, "")
        return json.loads(result.stdout)

    def seal(self, output=None):
        return self.run_cli("seal", self.source, output or self.segment, "--root", self.root)

    def verify(self, head, *, code=0, compare=False):
        extra = ["--root", self.root] if compare else []
        return self.run_cli("verify", self.segment, "--expected-head", head, *extra, code=code)

    def test_redacts_non_schema_fields_and_seals_deterministically(self):
        one = self.seal()
        two = self.root / "audit-copy.jsonl"
        self.assertEqual(one, self.seal(two))
        data = self.segment.read_bytes()
        self.assertEqual(data, two.read_bytes())
        self.assertNotIn(b"test-marker", data)
        rows = [json.loads(line) for line in data.splitlines()]
        self.assertEqual(rows[3]["event"], "unknown")
        self.assertEqual(rows[3]["outcome"], "unknown")
        verified = self.verify(one["head"])
        self.assertEqual((verified["count"], verified["integrity"]), (3, "verified"))
        self.assertEqual(verified["review_status"], "HOLD")
        self.assertEqual(verified["ids"], "NOT_ASSESSED")
        self.assertEqual(verified["deployment_scan"], "NOT_RUN")

    def test_modified_record_and_wrong_external_pin_are_invalid(self):
        one = self.seal()
        wrong = "0" * 64 if one["head"] != "0" * 64 else "1" * 64
        self.assertEqual(self.verify(wrong, code=2)["integrity"], "invalid")
        original = self.segment.read_bytes()
        self.segment.write_bytes(original.replace(b'"outcome":"blocked"',
                                                  b'"outcome":"observed"', 1))
        self.assertEqual(self.verify(one["head"], code=2)["integrity"], "invalid")
        self.segment.write_bytes(original + b"{}\n")
        self.assertEqual(self.verify(one["head"], code=2)["integrity"], "invalid")

    def test_valid_prefix_and_partial_line_are_incomplete(self):
        one = self.seal()
        original = self.segment.read_bytes()
        self.segment.write_bytes(b"".join(original.splitlines(keepends=True)[:-1]))
        self.assertEqual(self.verify(one["head"], code=1)["integrity"], "incomplete")
        self.segment.write_bytes(original[:-6])
        self.assertEqual(self.verify(one["head"], code=1)["integrity"], "incomplete")

    def test_metadata_missing_match_and_drift(self):
        one = self.seal()
        self.assertEqual(len(one["missing_metadata"]), 4)
        self.assertEqual(self.verify(one["head"], compare=True, code=1)["metadata"], "incomplete")
        for name in one["missing_metadata"]:
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("synthetic file\n")
        self.segment.unlink()
        complete = self.seal()
        self.assertEqual(complete["missing_metadata"], [])
        self.assertEqual(self.verify(complete["head"], compare=True)["metadata"], "matched")
        (self.root / "Cargo.lock").write_text("different synthetic file\n")
        result = self.verify(complete["head"], compare=True, code=1)
        self.assertEqual(result["integrity"], "verified")
        self.assertEqual(result["metadata"], "mismatch")

    def test_bounded_invalid_input_does_not_persist_or_echo(self):
        invalid = [
            b"x" * 4097 + b"\n", b"{}\n" * 1025, b"[]\n",
            b'{"event":"unknown","event":"egress_denied"}\n', b'{"x":NaN}\n',
            b'{"event":"unrecognized-test-marker"}\n', b"{}",
            b'{"x":' + b"[" * 1500 + b"0" + b"]" * 1500 + b"}\n",
        ]
        for fixture in invalid:
            with self.subTest(prefix=fixture[:20]):
                self.source.write_bytes(fixture)
                result = self.run_cli("seal", self.source, self.segment,
                                      "--root", self.root, code=2)
                self.assertFalse(self.segment.exists())
                self.assertNotIn("unrecognized-test-marker", json.dumps(result))

    def test_existing_output_is_unchanged_and_symlink_refused(self):
        self.seal()
        original = self.segment.read_bytes()
        self.run_cli("seal", self.source, self.segment, "--root", self.root, code=2)
        self.assertEqual(self.segment.read_bytes(), original)
        link = self.root / "source-link"
        link.symlink_to(self.source)
        self.run_cli("seal", link, self.root / "second", "--root", self.root, code=2)
        self.assertFalse((self.root / "second").exists())
