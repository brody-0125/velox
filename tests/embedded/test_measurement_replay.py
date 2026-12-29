"""Host fault schedules against the real Rust example, no device or wall clock."""
from itertools import product
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
MODEL = ROOT / "canonical_model/signals.yaml"
EXAMPLE = ROOT / "examples/measurement-replay.jsonl"
MS = 1_000_000
A = dict(session_id="A", source_id=7, generation=1, authority="fixture")
B = dict(A, session_id="B", generation=2)
C = dict(A, session_id="C", source_id=8)
GNSS = "GroundSpeed"
FL, FR = "front_left", "front_right"


def manifest(profile="native-gnss-fixture", recovery=3, sessions=(A,)):
    return dict(contract="measurement-replay/1", registry_version="1.1",
                profile=profile, recovery_samples=recovery, sessions=list(sessions))


def tick(now, uncertainty=0):
    return dict(contract="eit-event/1", gateway_epoch="sim-a", kind="tick",
                now_ns=now, now_uncertainty_ns=uncertainty)


def measured(ns, epoch="sim-a"):
    return dict(kind="measured", ns=ns, uncertainty_ns=0, epoch=epoch)


def deliver(seq, now, *, session=A, channel=GNSS, raw=None, result=None,
            capture=None, ingest=None, unit="m/s"):
    gnss = channel == GNSS
    reading = dict(kind="reading", scale=-6 if gnss else -3,
                   raw=raw if raw is not None else (12_500_000 if gnss else 12_500),
                   accuracy=dict(kind="unknown"))
    sample = dict(contract="eit-source/1", sequence=seq, channel=channel,
                  unit=unit, result=reading if result is None else result)
    return dict(tick(now), kind="deliver", clock_basis="simulation",
                ingest_ns=now if ingest is None else ingest, session=session,
                sample=sample, capture=measured(now) if capture is None else capture)


def normal():
    return [deliver(i, (i-1)*20*MS) for i in (1, 2, 3)]


def view(row, channel=GNSS, source=7):
    return row["views"][f"{source}/{channel}"]


class MeasurementReplay(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cargo = ["cargo", "build", "--locked", "--offline", "-p", "velox-runtime",
                 "--example", "measurement_replay", "--message-format=json"]
        log = subprocess.check_output(cargo, cwd=ROOT, text=True)
        paths = [x["executable"] for x in map(json.loads, log.splitlines())
                 if x.get("target", {}).get("name") == "measurement_replay"
                 and x.get("executable")]
        cls.binary, = paths

    def execute(self, events, header=None, bad=False, suffix="", model=MODEL):
        rows = [manifest() if header is None else header]
        rows += [dict(e, event_index=i) for i, e in enumerate(events, 1)]
        data = "".join(json.dumps(x, allow_nan=False)+"\n" for x in rows)+suffix
        with tempfile.TemporaryDirectory() as tmp:
            schedule = Path(tmp) / "events.jsonl"
            schedule.write_text(data)
            proc = subprocess.run([self.binary, model, schedule], capture_output=True,
                                  text=True, timeout=15, cwd=tmp)
        if bad:
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(proc.stdout, "")
            return
        self.assertEqual(proc.returncode, 0, proc.stderr)
        decisions = list(map(json.loads, proc.stdout.splitlines()))
        self.assertEqual([r["event_index"] for r in decisions], list(range(1, len(rows))))
        for event, row in zip(events, decisions, strict=True):
            self.assertEqual(row["now_ns"], event["now_ns"])
            self.assertIs(row["time_trusted"], False)
            self.assertNotIn("timestamp_utc", row)
            self.assertEqual(row["input"] is None, event["kind"] == "tick")
            for state in row["views"].values():
                self.assertEqual(state["value"] is not None, state["state"] == "fresh")
                self.assertEqual(state["quality"] == "OK", state["state"] == "fresh")
        return decisions

    def test_e01_e02_recovery_zero_and_range(self):
        for raw, expected in [(12_500_000, 12.5), (0, 0), (100_000_001, None)]:
            rows = self.execute(normal()[:2]+[deliver(3, 40*MS, raw=raw)])
            self.assertEqual([view(r)["recovery"] for r in rows[:2]], [[1, 3], [2, 3]])
            self.assertEqual(view(rows[-1])["value"], expected)
            if expected is None:
                self.assertEqual(rows[-1]["input"]["reason"], "invalid_value")

    def test_e03_e04_silence_and_delayed_capture(self):
        rows = self.execute(normal()+[tick(140*MS+d) for d in (-1, 0, 1)])
        self.assertEqual([view(r)["value"] for r in rows[-3:]], [12.5, 12.5, None])
        self.assertEqual(view(rows[-1])["reason"], "expired")
        row, = self.execute([deliver(1, 141*MS, capture=measured(40*MS))])
        self.assertEqual(row["input"], dict(status="rejected", reason="expired"))

    def test_e05_e06_sequence_gap_and_expiry(self):
        rows = self.execute([deliver(i, (i-1)*20*MS) for i in (1, 3, 4)])
        self.assertEqual(view(rows[-1])["value"], 12.5)
        rows = self.execute(normal()+[tick(141*MS)]+[
            deliver(i, (i-1)*20*MS) for i in (10, 11, 12)])
        self.assertEqual([view(r)["state"] for r in rows[3:]],
                         ["unavailable", "recovering", "recovering", "fresh"])

    def test_e07_e08_e18_duplicate_out_of_order_and_expiry(self):
        rows = self.execute([deliver(i, j*10*MS) for j, i in enumerate((1, 2, 2, 3))]
                            +[deliver(3, 130*MS+1)])
        self.assertEqual(rows[2]["input"]["reason"], "duplicate")
        self.assertEqual(view(rows[2])["recovery"], [2, 3])
        self.assertEqual(rows[-1]["input"]["reason"], "duplicate")
        self.assertEqual(view(rows[-1])["reason"], "expired")
        rows = self.execute([deliver(i, j*10*MS) for j, i in enumerate((1, 3, 2, 4))])
        self.assertEqual(rows[2]["input"]["reason"], "out_of_order")
        self.assertEqual(view(rows[-1])["value"], 12.5)

    def test_e09_e19_old_session_cannot_repopulate_or_revoke(self):
        events = normal()+[deliver(1, 80*MS, session=B),
                           deliver(4, 90*MS, capture=measured(60*MS)),
                           deliver(2, 100*MS, session=B),
                           deliver(3, 120*MS, session=B, raw=8_000_000),
                           deliver(5, 130*MS, result=dict(kind="disabled"))]
        runs = [self.execute(events, manifest(sessions=(A, B))) for _ in range(3)]
        self.assertEqual(runs[0], runs[1])
        self.assertEqual(runs[1], runs[2])
        rows = runs[0]
        self.assertEqual([view(r)["value"] for r in rows[3:]], [None, None, None, 8, 8])
        for i in (4, 7):
            self.assertEqual(rows[i]["session"], A)
            self.assertEqual(rows[i]["input"]["reason"], "old_generation")

    def test_e10_e11_e12_clock_evidence(self):
        for capture, reason in [(dict(kind="unknown"), "unknown_capture"),
                                (measured(0, "sim-b"), "epoch_mismatch"),
                                (measured(1), "future_timestamp"),
                                (dict(kind="bounded", max_delay_ns=2**64-1), "overflow")]:
            row, = self.execute([deliver(1, 1, ingest=0, capture=capture)])
            self.assertEqual(row["input"]["reason"], reason)
        for instant, uncertainty, reason in [
                (139*MS, MS, None), (139*MS, MS+1, "ttl_uncertain"),
                (139*MS, None, "unknown_clock_uncertainty"),
                (39*MS, 0, "clock_discontinuity")]:
            row = self.execute(normal()+[tick(instant, uncertainty)])[-1]
            self.assertEqual(view(row).get("reason"), reason)
            if reason is None:
                self.assertEqual(view(row)["state"], "fresh")

    def test_e13_value_free_withdrawal_consumes_position(self):
        for payload, reason in [(dict(kind="disabled"), "channel_disabled"),
                                (dict(kind="temporarily_unavailable"), "temporarily_unavailable"),
                                (dict(kind="invalid", reason="lost_fix"), "source_invalid")]:
            rows = self.execute(normal()+[deliver(4, 60*MS, result=payload),
                                          deliver(4, 61*MS)]+[
                deliver(i, (i-1)*20*MS) for i in (5, 6, 7)])
            self.assertEqual(rows[4]["input"]["reason"], "duplicate")
            self.assertEqual(view(rows[4])["reason"], reason)
            self.assertEqual([view(r)["value"] for r in rows[3:]], [None]*4+[12.5])
            if reason == "source_invalid":
                self.assertEqual(view(rows[3])["fault"], "lost_fix")

    def test_e14_e15_routing_unit_and_late_capture(self):
        for event in (deliver(1, 0, channel=FL), deliver(1, 0, session=C)):
            self.execute([event], bad=True)
        for event, reason in [(deliver(4, 60*MS, unit="km/h"), "invalid_unit"),
                              (deliver(4, 60*MS, capture=measured(30*MS)), "late_capture")]:
            row = self.execute(normal()+[event])[-1]
            self.assertEqual(view(row)["reason"], reason)
            self.assertIsNone(view(row)["value"])

    def test_e16_bounded_delay_includes_queue_residence(self):
        bound = dict(kind="bounded", max_delay_ns=80*MS)
        for drift, state in [(0, "fresh"), (1, "recovering")]:
            events = [deliver(i, ns, capture=bound) for i, ns in
                      enumerate((0, 20*MS+drift, 40*MS+drift), 1)]
            rows = self.execute(events+[tick(60*MS+drift), tick(60*MS+drift+1)])
            self.assertEqual(view(rows[2])["state"], state)
            self.assertEqual(view(rows[3])["age_bounds_ns"], [20*MS, 100*MS])
            self.assertEqual(view(rows[4])["reason"], "ttl_uncertain")
        row, = self.execute([deliver(1, 25*MS, ingest=0, capture=bound)])
        self.assertEqual(view(row)["age_bounds_ns"], [25*MS, 105*MS])
        self.assertIsNone(view(row)["value"])

    def test_e17_source_barrier_includes_silent_siblings_only(self):
        header = manifest("wheel-reference", 1, (A, B, C))
        rows = self.execute([deliver(1, 0, channel=FR), deliver(1, 0, channel=FL),
                             deliver(1, 0, channel=FR, session=C),
                             deliver(1, 20*MS, channel=FL, session=B),
                             deliver(2, 30*MS, channel=FR, capture=measured(10*MS)),
                             deliver(1, 40*MS, channel=FR, session=B, raw=8000),
                             tick(100*MS+1)], header)
        self.assertEqual(view(rows[2], FR)["value"], 12.5)
        self.assertEqual(view(rows[3], FR)["reason"], "source_restarted")
        self.assertEqual(view(rows[4], FR, 8)["value"], 12.5)
        self.assertEqual(rows[4]["input"]["reason"], "old_generation")
        self.assertIsNone(view(rows[4], FR)["value"])
        self.assertEqual(view(rows[6], FR)["value"], 8)
        self.assertIsNone(view(rows[6], FR, 8)["value"])

    def test_wheel_reference_uses_registry_limits_in_capture_time(self):
        # Change only signal 105. Other wheels must retain their own policy.
        before, after = MODEL.read_text().split("signal_id: 105", 1)
        after = after.replace("valid_range: [0.0, 100.0]", "valid_range: [8.0, 12.5]", 1)
        after = after.replace("default_ttl_ms: 100", "default_ttl_ms: 50", 1)
        with tempfile.TemporaryDirectory() as tmp:
            model = Path(tmp) / "limits.yaml"
            model.write_text(before + "signal_id: 105" + after)
            events = [
                deliver(1, 0, channel=FR, raw=13000),
                deliver(1, 0, channel=FL, raw=7999),
                deliver(2, MS, channel=FL, raw=8000),
                deliver(3, 2*MS, channel=FL, raw=12501),
                deliver(4, 12*MS, channel=FL, raw=12500, capture=measured(2*MS)),
                tick(52*MS), tick(52*MS+1),
            ]
            rows = self.execute(events, manifest("wheel-reference", 1), model=model)
        self.assertEqual([view(r, FL)["value"] for r in rows],
                         [None, None, 8, None, 12.5, 12.5, None])
        self.assertEqual(view(rows[-1], FL)["reason"], "expired")
        self.assertEqual(view(rows[-1], FR)["value"], 13)

    def test_registry_drift_rejects_both_profiles_before_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            model = Path(tmp) / "drift.yaml"
            model.write_text(MODEL.read_text().replace('signal_registry_version: "1.1"',
                                                       'signal_registry_version: "1.2"'))
            for profile, channel in [("wheel-reference", FL), ("native-gnss-fixture", GNSS)]:
                self.execute([deliver(1, 0, channel=channel)], manifest(profile, 1),
                             bad=True, model=model)

    def test_e22_no_partial_output_or_implicit_fallback(self):
        self.execute([], bad=True)
        self.execute(normal(), bad=True, suffix="{")
        self.execute(normal(), bad=True, suffix=json.dumps(dict(tick(1), event_index=3)))
        for override in [dict(contract="v1"), dict(recovery_samples=0),
                         dict(registry_version="1.2"), dict(sessions=[A, A])]:
            self.execute(normal(), dict(manifest(), **override), bad=True)
        for bad in [dict(kind="disabled", raw=0), dict(kind="reading"),
                    dict(kind="reading", raw=1, scale=-6,
                         accuracy=dict(kind="symmetric", bias=0, deviation=-1, scale=-1))]:
            self.execute(normal()+[deliver(4, 60*MS, result=bad)], bad=True)
        self.execute(normal()+[deliver(4, 60*MS, session=dict(A, generation=9))], bad=True)
        self.execute(normal(), manifest("wheel-reference"), bad=True)

    def test_every_six_sample_recovery_trace(self):
        # Match the independent model using the real Rust receiver. A withdrawal
        # separates traces. Each batch stays below the 4,096 event ceiling.
        kinds = ("reading", "disabled", "temporarily_unavailable")
        traces = list(product(kinds, repeat=6))
        self.assertEqual(len(traces), 729)
        for start in range(0, len(traces), 243):
            events, expected = [], []
            for trace in traces[start:start+243]:
                for i, kind in enumerate(("disabled", *trace)):
                    seq = len(events) + 1
                    events.append(deliver(seq, seq, raw=0, result=(
                        None if kind == "reading" else dict(kind=kind))))
                    eligible = i >= 3 and trace[i-3:i] == ("reading",)*3
                    expected.append(0 if eligible else None)
            self.assertEqual([view(row)["value"] for row in self.execute(events)], expected)

    def test_shared_embedded_vectors(self):
        def replay(name):
            path = ROOT / "tests/embedded" / name
            result = subprocess.run([self.binary, MODEL, path], capture_output=True,
                                    timeout=15, check=True, text=True)
            return list(map(json.loads, result.stdout.splitlines()))

        rows = replay("restart.jsonl")
        self.assertEqual([view(r, FL)["value"] for r in rows],
                         [None, None, 12.5, None, None, None, 8.0, 8.0, None])
        self.assertEqual(view(rows[4], FL)["recovery"], [1, 3])
        self.assertEqual(rows[4]["input"]["reason"], "old_generation")
        self.assertEqual(rows[-1]["input"]["reason"], "duplicate")
        self.assertEqual(view(rows[-1], FL)["reason"], "expired")
        rows = replay("withdrawal.jsonl")
        self.assertEqual([view(r)["value"] for r in rows],
                         [None, None, 12.5, None, None, None, 12.5])
        self.assertEqual(view(rows[2])["accuracy"]["deviation"], 0.3)
        self.assertEqual(view(rows[3])["reason"], "temporarily_unavailable")
        self.assertEqual(view(rows[3])["position"], [1, 4])

    def test_accuracy_and_strict_source_representation(self):
        for accuracy in [dict(kind="unknown"), dict(kind="no_measurement_error")]:
            event = deliver(1, 0)
            event["sample"]["result"]["accuracy"] = accuracy
            row, = self.execute([event], manifest(recovery=1))
            self.assertEqual(view(row)["accuracy"], accuracy)
            self.assertEqual(view(row)["value"], 12.5)
        event = deliver(1, 0)
        event["sample"]["result"]["scale"] = -3
        self.execute([event], bad=True)
        event = deliver(1, 0)
        del event["now_uncertainty_ns"]
        self.execute([event], bad=True)
        self.execute([dict(tick(0), sample={})], bad=True)
        self.execute([tick(0)] * 4097, bad=True)
        self.execute(normal(), bad=True, suffix='{"kind":"tick","kind":"tick"}')

    def test_checked_in_schedule_and_accuracy(self):
        proc = subprocess.run([self.binary, MODEL, EXAMPLE], text=True, check=True,
                              capture_output=True, timeout=15)
        rows = list(map(json.loads, proc.stdout.splitlines()))
        self.assertEqual([view(r, FL)["value"] for r in rows], [None, None, 12.5, None, None])
        self.assertEqual(view(rows[2], FL)["accuracy"],
                         dict(kind="symmetric", bias=0, deviation=0.3))
        self.assertEqual(view(rows[4], FL)["reason"], "channel_disabled")


if __name__ == "__main__":
    unittest.main()
