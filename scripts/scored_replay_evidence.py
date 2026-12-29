#!/usr/bin/env python3
"""Capture and independently check a bounded, local scored schedule."""
import argparse
from collections import Counter
import hashlib
import json
import math
from pathlib import Path
import subprocess
import tempfile

LIMIT = 16 << 20
FILES = ("registry.yaml", "schedule.jsonl", "decisions.jsonl", "rule.wasm")
SCHEMA = "velox.scored-replay/1"


def check(condition, message):
    if not condition:
        raise ValueError(message)


def read(path, limit=LIMIT):
    with path.open("rb") as f:
        data = f.read(limit + 1)
    check(0 < len(data) <= limit, f"empty or oversized {path.name}")
    return data


def digest(data):
    return hashlib.sha256(data).hexdigest()


def records(path):
    check(0 < path.stat().st_size <= LIMIT, "invalid stream size")
    with path.open("rb") as f:
        for line in f:
            if line.strip():
                row = json.loads(line)
                check(isinstance(row, dict), "record must be an object")
                yield row


def milli(value):
    check(type(value) in (int, float) and math.isfinite(value), "invalid reading")
    scaled = value * 1000.0
    if not math.isfinite(scaled):
        return None
    fraction, whole = math.modf(scaled)
    rounded = int(whole) + (fraction >= 0.5) - (fraction <= -0.5)
    return rounded if -(2**31) <= rounded < 2**31 else None


def summarize(root, rule):
    events = records(root / "schedule.jsonl")
    header = next(events, {})
    check(header.get("contract") == "measurement-replay/1", "unsupported input")
    inputs = Counter(accepted=0, ignored=0, rejected=0, ticks=0)
    outcomes = Counter(evaluated=0, fallback=0, skipped=0, unrepresentable=0)
    reasons = Counter()
    gaps = transitions = 0
    highest = {}
    previous = count = 0
    for event, row in zip(events, records(root / "decisions.jsonl"), strict=True):
        count += 1
        index = event["event_index"]

        def require(ok, reason):
            check(ok, f"event {index}: {reason}")

        require(count <= 16384 and type(index) is int and index > previous, "event order")
        previous = index
        require(event["contract"] == "eit-event/1" and row["event_index"] == index,
                "decision alignment")
        require(row["time_trusted"] is False and "timestamp_utc" not in row, "time trust")
        for key in ("now_ns", "gateway_epoch"):
            require(row[key] == event[key], key)
        for view in row["views"].values():
            fresh = view["state"] == "fresh"
            require(fresh == (view["quality"] == "OK") == (view["value"] is not None),
                    "view eligibility")
        eligible = False
        if event["kind"] == "tick":
            require(row["input"] is None and "sequence" not in row, "tick counted as input")
            inputs["ticks"] += 1
        else:
            session, sample = event["session"], event["sample"]
            source, generation = session["source_id"], session["generation"]
            channel, seq = sample["channel"], sample["sequence"]
            require(event["kind"] == "deliver" and row["session"] == session
                    and row["channel"] == channel and row["sequence"] == seq
                    and row["ingest_ns"] == event["ingest_ns"], "source identity")
            stream = (source, channel, generation)
            last = highest.get(stream)
            if last is not None and seq > last + 1:
                gaps += seq - last - 1
            highest[stream] = max(last or 0, seq)
            status = row["input"]["status"]
            require(status in ("accepted", "ignored", "rejected"), "input status")
            inputs[status] += 1
            if status != "accepted":
                reasons[row["input"]["reason"]] += 1
            view = row["views"][f"{source}/{channel}"]
            eligible = status == "accepted" and view["state"] == "fresh"
            if eligible:
                require(view["position"] == [generation, seq], "wrong scoring position")
        execution = row["execution"]
        state = execution["status"]
        require(state in outcomes and (state != "skipped") == eligible, "score eligibility")
        require(row["rule_revision"] == 1, "unexpected rule revision")
        outcomes[state] += 1
        if state == "evaluated":
            score = milli(view["value"])
            require(rule == "identity" and type(execution["score"]) is int
                    and execution["score"] == score, "wrong identity score")
        else:
            require("score" not in execution, "score without successful execution")
        if state == "fallback":
            require(milli(view["value"]) is not None, "fallback without representable input")
            require(execution["newly_quarantined"] is (transitions == 0), "quarantine count")
            transitions += int(execution["newly_quarantined"])
            reasons["rule/" + execution["cause"]] += 1
        if state == "unrepresentable":
            require(milli(view["value"]) is None, "spurious overflow")
    check(count and sum(inputs.values()) == sum(outcomes.values()) == count, "event balance")
    return dict(events=count, inputs=dict(inputs), executions=dict(outcomes),
                reasons=dict(reasons), quarantine_transitions=transitions,
                observed_sequence_gaps=gaps, confirmed_source_loss=None,
                degraded=bool(outcomes["fallback"] or outcomes["unrepresentable"]),
                contract=header["contract"], registry_version=header["registry_version"],
                profile=header["profile"], sessions=header["sessions"],
                recovery_samples=header["recovery_samples"])


def inventory(root):
    return {name: digest(read(root / name)) for name in FILES}


def verify(root):
    manifest = json.loads(read(root / "complete.json", 1 << 20))
    check(manifest["schema"] == SCHEMA and manifest["completed"] is True, "incomplete run")
    build = manifest["executable_sha256"]
    check(isinstance(build, str) and len(build) == 64 and all(c in "0123456789abcdef" for c in build),
          "invalid executable identity")
    check(manifest["rule"] in ("identity", "trap"), "unrecognized rule")
    check(manifest["sha256"] == inventory(root), "artifact digest mismatch")
    check(manifest["summary"] == summarize(root, manifest["rule"]), "summary mismatch")
    return manifest


def capture(binary, registry, schedule, destination, rule="identity"):
    binary = binary.resolve(strict=True)
    check(rule in ("identity", "trap"), "unsupported example rule")
    check(not destination.exists(), "use a new output path")
    with tempfile.TemporaryDirectory(dir=destination.parent) as tmp:
        stage = Path(tmp)
        model, source = stage / "registry.yaml", stage / "schedule.jsonl"
        model.write_bytes(read(registry, 1 << 20))
        source.write_bytes(read(schedule))
        with binary.open("rb") as handle:
            build = hashlib.file_digest(handle, "sha256").hexdigest()
        wasm = subprocess.check_output([binary, "--rule-wasm", rule], timeout=15)
        check(wasm.startswith(bytes([0]) + b"asm"), "missing Wasm fixture")
        (stage / "rule.wasm").write_bytes(wasm)
        with (stage / "decisions.jsonl").open("xb") as out:
            subprocess.run([binary, model, source, rule], stdout=out, check=True, timeout=60)
        manifest = dict(schema=SCHEMA, completed=True, rule=rule, executable_sha256=build,
                        sha256=inventory(stage), summary=summarize(stage, rule))
        (stage / "complete.json").write_text(json.dumps(manifest, sort_keys=True) + "\n")
        verify(stage)
        # Never replace a competing run. Publish the completion marker last.
        destination.mkdir(mode=0o700)
        for name in (*FILES, "complete.json"):
            (stage / name).rename(destination / name)
    return manifest


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    save = commands.add_parser("capture")
    for arg in ("binary", "registry", "schedule", "destination"):
        save.add_argument(arg, type=Path)
    save.add_argument("--rule", choices=("identity", "trap"), default="identity")
    commands.add_parser("verify").add_argument("destination", type=Path)
    args = parser.parse_args()
    result = (verify(args.destination) if args.command == "verify" else
              capture(args.binary, args.registry, args.schedule, args.destination, args.rule))
    print(json.dumps(result, indent=2))
