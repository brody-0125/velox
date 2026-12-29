"""Conformance vectors for a sender, a fixture authority and a host receiver."""

import json
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1]
with patch.object(sys, "path", [str(SCRIPTS), *sys.path]):
    import embedded_contract as eit

FIXTURES = SCRIPTS.parent / "tests" / "embedded"
MS = 1_000_000


def session(name, generation, source=7):
    return dict(session_id=name, source_id=source, generation=generation, authority="fixture")


def manifest(profile="wheel-reference"):
    return dict(contract="measurement-replay/1", profile=profile, registry_version="1.1",
                recovery_samples=3, sessions=[session("A", 1), session("B", 2)])


def measured(ms):
    return dict(kind="measured", epoch="sim-a", ns=ms * MS, uncertainty_ns=0)


def sample(seq=1, *, channel="front_left", raw=12500, scale=-3):
    return dict(contract="eit-source/1", sequence=seq, channel=channel, unit="m/s",
                result=dict(kind="reading", raw=raw, scale=scale, accuracy=dict(kind="unknown")))


def restart_vector():
    schedule = eit.Schedule(manifest())
    for seq in range(1, 5):
        t = (seq - 1) * 20
        key = schedule.record("A", json.dumps(sample(seq)), measured(t))
        if seq == 4:
            delayed = key
        else:
            schedule.deliver(key, t * MS, t * MS)
    for seq in range(1, 4):
        t = 80 + (seq - 1) * 20
        key = schedule.record("B", json.dumps(sample(seq, raw=8000)), measured(t))
        schedule.deliver(key, t * MS, t * MS)
        if seq == 1:
            schedule.deliver(delayed, 90 * MS, 90 * MS)
    schedule.tick(220 * MS)
    schedule.deliver(key, 220 * MS + 1, 220 * MS + 1)
    return schedule


def state_vector():
    schedule = eit.Schedule(manifest("native-gnss-fixture"))
    for seq in range(1, 8):
        t = (seq - 1) * 20
        row = sample(seq, channel="GroundSpeed", raw=12500000, scale=-6)
        row["result"]["accuracy"] = dict(kind="symmetric", bias=0, deviation=3, scale=-1)
        if seq == 4:
            row["result"] = {"kind": "temporarily_unavailable"}
        key = schedule.record("A", json.dumps(row), measured(t))
        schedule.deliver(key, t * MS, t * MS)
    return schedule


class EmbeddedContract(unittest.TestCase):
    def test_fixed_vectors(self):
        for name, build in [("restart", restart_vector), ("withdrawal", state_vector)]:
            with self.subTest(name=name):
                self.assertEqual(build().jsonl(), (FIXTURES / f"{name}.jsonl").read_text())

    def test_order_and_generation_are_independent_of_delivery_time(self):
        rows = list(map(json.loads, restart_vector().jsonl().splitlines()))[1:]
        self.assertEqual([r["event_index"] for r in rows], list(range(1, 10)))
        positions = [(r["session"]["generation"], r["sample"]["sequence"])
                     for r in rows if r["kind"] == "deliver"]
        self.assertEqual(positions, [(1, 1), (1, 2), (1, 3), (2, 1), (1, 4),
                                     (2, 2), (2, 3), (2, 3)])
        self.assertEqual(rows[4]["capture"]["ns"], 60 * MS)
        self.assertNotIn("sample", rows[7])
        self.assertEqual(rows[6]["sample"], rows[8]["sample"])

    def test_preserves_independent_scales_and_absence(self):
        rows = list(map(json.loads, state_vector().jsonl().splitlines()))
        reading = rows[1]["sample"]["result"]
        error = reading["accuracy"]
        self.assertEqual(reading["raw"] / 10 ** -reading["scale"], 12.5)
        self.assertEqual(error["deviation"] / 10 ** -error["scale"], 0.3)
        self.assertEqual(rows[4]["sample"]["result"], {"kind": "temporarily_unavailable"})

    def test_scope_and_clock_evidence_are_pinned_before_delivery(self):
        header = manifest()
        schedule = eit.Schedule(header)
        capture = {"kind": "bounded", "max_delay_ns": 80 * MS}
        key = schedule.record("A", json.dumps(sample()), capture)
        header["sessions"][0]["generation"] = 99
        capture["max_delay_ns"] = 0
        schedule.deliver(key, 10 * MS, 35 * MS)
        schedule.tick(34 * MS, uncertainty_ns=None)
        _, event, tick = map(json.loads, schedule.jsonl().splitlines())
        self.assertEqual(event["session"]["generation"], 1)
        self.assertEqual(event["capture"]["max_delay_ns"] + event["now_ns"]
                         - event["ingest_ns"], 105 * MS)
        self.assertLess(tick["now_ns"], event["now_ns"])
        self.assertIsNone(tick["now_uncertainty_ns"])

    def test_channels_and_sources_have_independent_sequences(self):
        header = manifest()
        header["sessions"].append(session("C", 1, 8))
        schedule = eit.Schedule(header)
        for sid in ("A", "B", "C"):
            for channel in eit.CHANNELS["wheel-reference"]:
                row = sample(channel=channel, raw=0)
                key = schedule.record(sid, json.dumps(row), {"kind": "unknown"})
                schedule.deliver(key, 0, 0)
        self.assertEqual(len(schedule.jsonl().splitlines()), 13)

    def test_reject_unadmitted_or_reused_sessions(self):
        for sessions in ([], [session("A", 1), session("A", 2)],
                         [session("A", 2), session("B", 1)],
                         [session("A", 1), session("B", 1)],
                         [dict(session("A", 1), authority="device")]):
            with self.subTest(sessions=sessions), self.assertRaises(ValueError):
                eit.Schedule(dict(manifest(), sessions=sessions))
        schedule = eit.Schedule(manifest())
        with self.assertRaises(ValueError):
            schedule.record("missing", json.dumps(sample()), measured(0))
        with self.assertRaises(ValueError):
            schedule.deliver((7, "front_left", 99, 1), 0, 0)
        with self.assertRaises(ValueError):
            schedule.jsonl()

    def test_malformed_inputs_never_consume_a_position(self):
        row = sample()
        reading = row["result"]
        bad = [dict(row, signal_id=105), dict(row, contract="eit-source/2"),
               dict(row, sequence=True), dict(row, sequence=0), dict(row, sequence=2**64),
               sample(2), sample(channel="GroundSpeed", scale=-6), sample(scale=-6),
               sample(raw=2**31), sample(raw=1.0), sample(raw=None), sample(raw=float("nan")),
               dict(row, result=dict(kind="disabled", raw=0)),
               dict(row, result=dict(kind="temporarily_unavailable", accuracy={})),
               dict(row, result=dict(reading, accuracy=dict(kind="symmetric", bias=0,
                                                            deviation=-1, scale=-1)))]
        lines = [json.dumps(item) for item in bad]
        lines.extend(['{"sequence":1,' + json.dumps(row)[1:], "{", " " * 4097])
        schedule = eit.Schedule(manifest())
        for line in lines:
            with self.subTest(line=line[:100]), self.assertRaises(ValueError):
                schedule.record("A", line, measured(0))
        schedule.record("A", json.dumps(row), measured(0))
        with self.assertRaises(ValueError):
            schedule.record("A", json.dumps(row), measured(0))

    def test_faults_and_structural_errors_are_distinct(self):
        schedule = eit.Schedule(manifest())
        with self.assertRaises(ValueError):
            schedule.record("A", json.dumps(sample()), {"kind": "unknown", "ns": 0})
        for i, result in enumerate([{"kind": "disabled"}, {"kind": "invalid", "reason": "io"},
                                    dict(sample()["result"], accuracy={"kind": "no_measurement_error"})], 1):
            row = dict(sample(i), result=result, unit="km/h")
            key = schedule.record("A", json.dumps(row), measured(i))
            schedule.deliver(key, 0, 0)
        self.assertEqual(len(schedule.jsonl().splitlines()), 4)

    def test_host_clock_and_session_limits(self):
        schedule = eit.Schedule(manifest())
        with self.assertRaises(ValueError):
            schedule.tick(1, epoch="sim")
        with self.assertRaises(ValueError):
            schedule.record("A", json.dumps(sample()), dict(measured(0), epoch="other"))
        schedule.tick(1, epoch="sim-b")
        sessions = [session(str(i), i) for i in range(1, 33)]
        eit.Schedule(dict(manifest(), sessions=sessions))
        with self.assertRaises(ValueError):
            eit.Schedule(dict(manifest(), sessions=sessions + [session("33", 33)]))
        with self.assertRaises(ValueError):
            schedule.record("A", json.dumps(dict(sample(), unit="℃" * 11)), measured(0))

    def test_loss_is_applied_after_capture(self):
        schedule = eit.Schedule(manifest())
        for seq in range(1, 5):
            key = schedule.record("A", json.dumps(sample(seq)), measured(seq))
            if seq != 2:
                schedule.deliver(key, seq * MS, seq * MS)
        rows = list(map(json.loads, schedule.jsonl().splitlines()))[1:]
        self.assertEqual([r["sample"]["sequence"] for r in rows], [1, 3, 4])

    def test_versions_and_recovery(self):
        for patch_ in (dict(contract="measurement-replay/2"), dict(registry_version="1.0"),
                       dict(profile="production"), dict(recovery_samples=0),
                       dict(recovery_samples=True), dict(extra=1)):
            with self.subTest(patch=patch_), self.assertRaises(ValueError):
                eit.Schedule(dict(manifest(), **patch_))

    def test_limits(self):
        with patch.object(eit, "MAX_EVENTS", 1):
            schedule = eit.Schedule(manifest())
            schedule.tick(0)
            with self.assertRaises(ValueError):
                schedule.tick(1)
