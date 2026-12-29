"""Local accounting tests. The interoperability job uses the real receiver."""
from copy import deepcopy
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import scored_replay_evidence as evidence


class EvidenceTest(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        session = dict(session_id="A", source_id=7, generation=1, authority="fixture")
        self.header = dict(contract="measurement-replay/1", profile="wheel-reference",
                           registry_version="1.1", sessions=[session], recovery_samples=1)
        self.events, self.rows = [], []
        for i, seq in enumerate((1, 3, 2, 3, None), 1):
            event = dict(event_index=i, now_ns=i, gateway_epoch="sim-a")
            view = dict(position=[1, 1 if i == 1 else 3], state="fresh", quality="OK", value=0)
            row = dict(event, time_trusted=False, rule_revision=1, input=None,
                       views={"7/front_left": view}, execution=dict(status="skipped"))
            event.update(contract="eit-event/1", kind="tick")
            if seq is not None:
                event.update(kind="deliver", session=session, ingest_ns=i,
                             sample=dict(channel="front_left", sequence=seq))
                row.update(session=session, sequence=seq, channel="front_left", ingest_ns=i)
                if i <= 2:
                    row.update(input=dict(status="accepted"), execution=dict(status="evaluated", score=0))
                else:
                    reason = "out_of_order" if i == 3 else "duplicate"
                    row["input"] = dict(status="ignored", reason=reason)
            self.events.append(event)
            self.rows.append(row)
        self.write("schedule", [self.header, *self.events])
        self.write("decisions", self.rows)

    def write(self, name, rows):
        (self.root / (name + ".jsonl")).write_text("".join(json.dumps(r) + "\n" for r in rows))

    def test_rust_milli_contract(self):
        for value, result in [(0.0005, 1), (-0.0005, -1), (0.0004999999999999999, 0),
                              (-2147483.648, -(2**31)), (-2147483.6485, None),
                              (2147483.6475, None)]:
            self.assertEqual(evidence.milli(value), result)
        with self.assertRaises(ValueError):
            evidence.milli(True)

    def test_gap_is_not_confirmed_loss(self):
        result = evidence.summarize(self.root, "identity")
        self.assertEqual(result["observed_sequence_gaps"], 1)
        self.assertIsNone(result["confirmed_source_loss"])
        self.assertEqual(result["inputs"], dict(accepted=2, ignored=2, ticks=1, rejected=0))
        self.assertEqual(result["executions"]["skipped"], 3)

    def test_no_missing_or_extra_decisions(self):
        for rows in (self.rows[:-1], self.rows + self.rows[:1]):
            self.write("decisions", rows)
            with self.assertRaises(ValueError):
                evidence.summarize(self.root, "identity")

    def test_no_rescoring_or_misassociation(self):
        for i, change in [(2, dict(execution=dict(status="evaluated", score=0))),
                          (4, dict(execution=dict(status="skipped", score=0))),
                          (1, dict(sequence=10)), (0, dict(time_trusted=True)),
                          (1, dict(execution=dict(status="evaluated", score=1)))]:
            rows = deepcopy(self.rows)
            rows[i].update(change)
            self.write("decisions", rows)
            with self.assertRaisesRegex(ValueError, f"event {i+1}:"):
                evidence.summarize(self.root, "identity")

    def test_incomplete_modified_or_recounted_run(self):
        with self.assertRaises(FileNotFoundError):
            evidence.verify(self.root)
        for name in ("registry.yaml", "rule.wasm"):
            (self.root / name).write_bytes(b"fixture")
        manifest = dict(schema=evidence.SCHEMA, completed=True, rule="identity",
                        executable_sha256="a"*64, sha256=evidence.inventory(self.root),
                        summary=evidence.summarize(self.root, "identity"))
        marker = self.root / "complete.json"
        marker.write_text(json.dumps(manifest))
        self.assertEqual(evidence.verify(self.root), manifest)
        manifest["summary"]["events"] += 1
        marker.write_text(json.dumps(manifest))
        with self.assertRaisesRegex(ValueError, "summary"):
            evidence.verify(self.root)
        (self.root / "rule.wasm").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "digest"):
            evidence.verify(self.root)
