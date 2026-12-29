"""Drive the compiled Ariel OS task and the Velox receiver over independent pipes."""
import argparse
from contextlib import ExitStack
import json
from pathlib import Path
import signal
import sys

from receiver.host import Process, Receiver, check

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
from embedded_contract import Schedule

MS = 1_000_000
SPEED = 12_500_000
MANIFEST = dict(contract="measurement-replay/1", registry_version="1.1",
                profile="native-gnss-fixture", recovery_samples=3,
                sessions=[dict(session_id=name, source_id=7, generation=g, authority="fixture")
                          for g, name in enumerate(("A", "B"), 1)])


class Run:
    def __init__(self, args, stack, directory):
        self.args, self.stack = args, stack
        self.trace = stack.enter_context((directory / "trace.jsonl").open("x"))
        self.schedule = Schedule(MANIFEST)
        self.receiver = stack.enter_context(Receiver(args.receiver))
        self.receiver.begin(MANIFEST)
        self.record(receiver=self.receiver.child.pid, manifest=MANIFEST)
        self.start("A")
        self.sent, self.delivered, self.drops = set(), set(), set()
        self.decisions = []
        self.readings = {}

    def record(self, **row):
        print(json.dumps(row, separators=(",", ":")), file=self.trace, flush=True)

    def start(self, sid):
        self.sid = sid
        self.sender = self.stack.enter_context(Process([self.args.sender], b"EIT1 "))
        check(self.sender.receive() == "READY", "sender handshake")
        self.record(session=sid, sender=self.sender.child.pid)
        self.count = 0

    def restart(self):
        old = self.sender.child
        old.kill()
        check(old.wait(timeout=10) == -signal.SIGKILL, "sender did not crash as requested")
        self.record(killed=old.pid)
        self.start("B")
        check(old.pid != self.sender.child.pid and self.receiver.child.poll() is None,
              "restart did not isolate sender")

    def take(self, ms, command=SPEED, capture=None):
        self.sender.send(str(command))
        line = self.sender.receive()
        self.count += 1
        if capture is None:
            capture = dict(kind="measured", epoch="sim-a", ns=ms * MS, uncertainty_ns=0)
        key = self.schedule.record(self.sid, line, capture)
        check(key[3] == self.count, "sender sequence")
        self.sent.add(key)
        self.readings[key] = json.loads(line)["result"]
        self.record(original=json.loads(line), key=key, capture=capture)
        return key

    def drop(self, ms):
        key = self.take(ms)
        self.drops.add(key)
        self.record(dropped=key)

    def step(self, event, state, disposition, value=None):
        self.record(event=event)
        row = self.receiver.step(event)
        self.record(decision=row)
        self.decisions.append(row)
        view = row["views"]["7/GroundSpeed"]
        inp = row["input"]
        actual = None if inp is None else (inp["status"], inp.get("reason"))
        check(actual == disposition, (disposition, row))
        if isinstance(state, int):
            check(view["state"] == "recovering" and view["recovery"] == [state, 3], row)
        elif state == "fresh":
            check(view["state"] == "fresh" and view["quality"] == "OK", row)
            check(view["accuracy"] == dict(kind="symmetric", bias=0, deviation=0.3), row)
        else:
            check(view["state"] == "unavailable" and view["reason"] == state, row)
        check(view["value"] == value, (value, row))
        return view

    def send(self, key, ms, state, value=None, *, reason=None, extra=0, ingest=None,
             uncertainty=0, change=None):
        ns = ms * MS + extra
        event = self.schedule.deliver(key, ns if ingest is None else ingest * MS, ns,
                                      uncertainty_ns=uncertainty)
        self.delivered.add(key)
        if change:
            change(event["sample"])
        if reason in ("duplicate", "old_generation", "out_of_order"):
            expected = ("ignored", reason)
        elif reason:
            expected = ("rejected", reason)
        else:
            expected = ("accepted", None)
        return self.step(event, state, expected, value)

    def tick(self, ns, state, value=None, uncertainty=0):
        return self.step(self.schedule.tick(ns, uncertainty_ns=uncertainty), state, None, value)

    def warm(self, raw=SPEED):
        self.send(self.take(0), 0, 1)
        self.send(self.take(20), 20, 2)
        key = self.take(40, raw)
        self.send(key, 40, "fresh", raw / 1_000_000)
        return key

    def finish(self):
        self.sender.finish("stop", self.count)
        self.receiver.done()
        check(self.sent - self.delivered == self.drops, "unexpected loss")
        self.record(sender_end=self.count, receiver_end=len(self.decisions),
                    missing=sorted(self.drops))
        return self.decisions


def scenario(name, r):
    if name == "E01":
        r.warm()
    elif name == "E02":
        r.warm(0)
        r.send(r.take(60, 100_000_001), 60, "invalid_value", reason="invalid_value")
    elif name == "E03":
        r.warm()
        r.tick(140 * MS - 1, "fresh", 12.5)
        r.tick(140 * MS, "fresh", 12.5)
        r.tick(140 * MS + 1, "expired")
    elif name == "E04":
        r.send(r.take(40), 141, "expired", reason="expired")
    elif name == "E05":
        r.send(r.take(0), 0, 1)
        r.drop(20)
        r.send(r.take(40), 40, 2)
        r.send(r.take(60), 60, "fresh", 12.5)
    elif name == "E06":
        r.warm()
        for t in range(60, 180, 20):
            r.drop(t)
        r.tick(141 * MS, "expired")
        r.send(r.take(180), 180, 1)
        r.send(r.take(200), 200, 2)
        r.send(r.take(220), 220, "fresh", 12.5)
    elif name == "E07":
        r.send(r.take(0), 0, 1)
        second = r.take(20)
        r.send(second, 20, 2)
        r.send(second, 21, 2, reason="duplicate")
        third = r.take(40)
        r.send(third, 40, "fresh", 12.5)
        r.send(third, 139, "fresh", 12.5, reason="duplicate")
        r.send(third, 140, "expired", reason="duplicate", extra=1)
    elif name == "E08":
        r.send(r.take(0), 0, 1)
        earlier = r.take(20)
        r.send(r.take(40), 40, 2)
        r.send(earlier, 50, 2, reason="out_of_order")
        r.send(r.take(60), 60, "fresh", 12.5)
    elif name == "E09":
        r.warm()
        held = r.take(60)
        r.restart()
        r.send(r.take(80, 8000000), 80, 1)
        r.send(held, 90, 1, reason="old_generation")
        r.send(r.take(100, 8000000), 100, 2)
        view = r.send(r.take(120, 8000000), 120, "fresh", 8.0)
        check(view["position"] == [2, 3], view)
    elif name == "E10":
        for i, (capture, reason) in enumerate([
            (dict(kind="unknown"), "unknown_capture"),
            (dict(kind="measured", epoch="sim-b", ns=0, uncertainty_ns=0), "epoch_mismatch"),
            (dict(kind="measured", epoch="sim-a", ns=41*MS, uncertainty_ns=0), "future_timestamp"),
        ]):
            r.send(r.take(i*20, capture=capture), i*20, reason, reason=reason)
    elif name == "E11":
        r.warm()
        r.tick(139 * MS, "fresh", 12.5, uncertainty=MS)
        r.tick(139 * MS, "ttl_uncertain", uncertainty=MS+1)
        r.send(r.take(160), 160, "unknown_clock_uncertainty",
               reason="unknown_clock_uncertainty", uncertainty=None)
    elif name == "E12":
        r.warm()
        r.tick(39 * MS, "clock_discontinuity")
        r.send(r.take(60), 60, 1)
        r.send(r.take(80), 80, 2)
        r.send(r.take(100), 100, "fresh", 12.5)
    elif name in ("E13", "E13-disabled"):
        original = r.warm()
        disabled = name.endswith("disabled")
        reason = "channel_disabled" if disabled else "temporarily_unavailable"
        key = r.take(60, "disabled" if disabled else "unavailable")
        r.send(key, 60, reason, reason=reason)
        # Reuse a real reading as a correction at the already consumed position.
        r.send(key, 61, reason, reason="duplicate",
               change=lambda s: s.update(result=r.readings[original]))
        r.send(r.take(80), 80, 1)
        r.send(r.take(100), 100, 2)
        r.send(r.take(120), 120, "fresh", 12.5)
    elif name == "E14":
        r.warm()
        # Admission errors must leave the healthy subscription alone.
        r.sender.send(str(SPEED))
        line = r.sender.receive()
        r.count += 1
        capture = dict(kind="measured", epoch="sim-a", ns=60*MS, uncertainty_ns=0)
        wrong = dict(json.loads(line), channel="unregistered")
        for sid, raw, error in [("other", line, "unadmitted session"),
                                ("A", json.dumps(wrong), "channel outside profile")]:
            try:
                r.schedule.record(sid, raw, capture)
            except ValueError as exc:
                check(str(exc) == error, exc)
                r.record(admission_error=error)
            else:
                raise AssertionError(error)
        r.tick(50*MS, "fresh", 12.5)
        key = r.schedule.record("A", line, capture)
        r.sent.add(key)
        r.record(original=json.loads(line), key=key, capture=capture)
        r.send(key, 60, "invalid_unit", reason="invalid_unit",
               change=lambda s: s.update(unit="km/h"))
    elif name == "E15":
        r.warm()
        r.send(r.take(30), 60, "late_capture", reason="late_capture")
    elif name.startswith("E16"):
        def bounded(t):
            return r.take(t, capture=dict(kind="bounded", max_delay_ns=80*MS))
        if name == "E16-queue":
            r.send(bounded(0), 25, "ttl_uncertain", reason="ttl_uncertain", ingest=0)
        elif name == "E16-jitter":
            r.send(bounded(0), 0, 1)
            r.send(bounded(20), 20, 1, extra=1)
            r.send(bounded(40), 40, 2, extra=1)
        else:
            r.send(bounded(0), 0, 1)
            r.send(bounded(20), 20, 2)
            r.send(bounded(40), 40, "fresh", 12.5)
            r.tick(60 * MS, "fresh", 12.5)
            r.tick(60 * MS + 1, "ttl_uncertain")
    else:
        raise ValueError(name)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("sender", type=Path)
    parser.add_argument("receiver", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    args.output.mkdir()
    cases = [f"E{i:02}" for i in range(1, 17)] + ["E13-disabled", "E16-queue", "E16-jitter"]
    reference = {}
    failures = []
    for repeat in range(3):
        for name in cases:
            directory = args.output / f"{repeat}-{name}"
            directory.mkdir()
            try:
                with ExitStack() as stack:
                    run = Run(args, stack, directory)
                    scenario(name, run)
                    rows = run.finish()
                    check(reference.setdefault(name, rows) == rows, "nondeterministic decisions")
                    print(f"PASS {directory.name}: {len(rows)} decisions; "
                          f"{len(run.sent)} originals, {len(run.drops)} drops", flush=True)
            except Exception as exc:
                failures.append(directory.name)
                print(f"FAIL {directory.name}: {exc!r}", flush=True)
    summary = dict(cases=len(cases), repetitions=3, failures=failures,
                   decisions_per_pass=sum(map(len, reference.values())))
    (args.output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(summary)
    check(not failures, failures)


if __name__ == "__main__":
    main()
