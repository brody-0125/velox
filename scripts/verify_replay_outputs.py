#!/usr/bin/env python3
"""Check sealed v1 artifacts for the bundled signal catalog and VSS overlay."""
import argparse
import json
import math
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# Independent expectations for the bundled profile. No YAML runtime dependency.
NAMES = dict(enumerate((
    "vehicle_speed_mps", "steering_angle_rad", "battery_pack_voltage_v",
    "battery_cell_temp_max_c", "wheel_speed_fl_mps", "wheel_speed_fr_mps",
    "wheel_speed_rl_mps", "wheel_speed_rr_mps",
), 101))
MAPPED = {
    101: ("Vehicle.Speed", "km/h", 3.6),
    102: ("Vehicle.Chassis.SteeringWheel.Angle", "degrees", 57.29577951308232),
}


def lines(path):
    with path.open(encoding="utf-8") as stream:
        for line in stream:
            if line.strip():
                yield json.loads(line)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def natural(value):
    return type(value) is int and value >= 0


def check_row(row, seq, quality_key="quality", loss_key="reported_overruns"):
    require(natural(row["frame_seq"]) and row["frame_seq"] == seq, f"frame order at {seq}")
    require(row["time_trusted"] is False and "timestamp_utc" not in row, "clock trust")
    require(natural(row[loss_key]) and row[loss_key] == 0, "loss in sealed replay")
    quality, value = row[quality_key], row["value"]
    require(quality in ("OK", "STALE", "INVALID"), "unknown signal quality")
    if quality == "OK":
        require(type(value) in (int, float) and math.isfinite(value), "missing or invalid value")
    else:
        require(value is None, "ineligible sample exposed a value")
    return quality


def check_rule(row, quality, example):
    score, fallback, quarantined = row["score"], row["fallback"], row["newly_quarantined"]
    require(type(fallback) is bool and type(quarantined) is bool, "rule state")
    require(not quarantined or fallback, "quarantine without fallback")
    if quality != "OK" or fallback:
        require(score is None, "ineligible or fallback score")
        require(not fallback or quality == "OK", "rule ran on ineligible sample")
    else:
        require(type(score) is int and -(2**31) <= score < 2**31, "invalid rule score")
        if example:
            require(score == (10000, 250)[row["frame_seq"] - 1], "example rule score")


def check_projection(row, seq, signal, diag, known_value, invalid, stale):
    quality = check_row(row, seq, loss_key="observed_overruns")
    path, unit, scale = MAPPED[signal]
    require((row["vss_path"], row["unit"]) == (path, unit), "wrong projection")
    require(row["ingest_boot_ns"] == diag["ingest_boot_ns"], "VSS ingest time")
    require((quality == "INVALID") == invalid and (not stale or quality == "STALE"),
            "VSS quality")
    if quality == "OK" and known_value is not None:
        expected = known_value * scale
        if signal == 102:
            expected = math.copysign(math.floor(abs(expected) + 0.5), expected)
        require(math.isclose(row["value"], expected, rel_tol=1e-12), "VSS conversion")


def verify(root, *, example=False):
    collector = json.loads((root / "collector.json").read_text())
    count = collector["published"]
    require(natural(count) and 1 <= count <= 1 << 18
            and collector.get("ipc") == "sealed_memfd_v1"
            and collector.get("time_trusted") is False
            and collector.get("mode") == "offline_replay"
            and collector.get("transport_mode") == "listen_only", "invalid offline replay boundary")
    metrics = json.loads((root / "metrics.json").read_text())
    for key in (metrics["processed"], metrics["histogram"]["count"]):
        require(natural(key) and key == count, "metrics count")
    require(metrics["remote_exported"] is False and natural(metrics["reported_overruns"])
            and metrics["reported_overruns"] == 0, "metrics discrepancy")
    readers = [lines(root / f"{name}.jsonl") for name in ("diag", "spool", "sentinel")]
    if example:
        require(count == 4, "unexpected example length")
        readers.append(lines(ROOT / "examples/replay.jsonl"))
    projections = lines(root / "vss.jsonl")
    projected = fallbacks = 0
    for seq, *records in zip(range(1, count + 1), *readers, strict=True):
        diag, spool, sentinel = records[:3]
        signal = diag["signal_id"]
        require(natural(signal) and signal in NAMES and signal == spool["signal_id"], "signal ID")
        require(natural(diag["ingest_boot_ns"]) and diag["ingest_boot_ns"] == spool["ingest_boot_ns"],
                "inconsistent ingest time")
        source = records[3] if example else None
        if source:
            require(signal == source["signal_id"], "unexpected example signal")
        known = source["value"] if source else None
        invalid = seq == 3 if example else diag["signal_quality"] == "INVALID"
        stale = example and source["quality"] == 1
        ttl_ns = 1_000_000_000 if signal in (103, 104) else 100_000_000
        for row in (diag, spool, sentinel):
            require(row["canon_signal"] == NAMES[signal], "canonical identity")
            quality = check_row(row, seq, "quality" if row is sentinel else "signal_quality")
            age = row["ingest_age_ns"]
            require(natural(age) and (quality == "INVALID") == invalid, "invalid quality or age")
            if not invalid:
                if stale or age > ttl_ns:
                    require(quality == "STALE", "expired sample")
                elif example:
                    require(quality == "OK", "unexpected stale example")
            if quality == "OK":
                if known is None:
                    known = row["value"]
                require(row["value"] == known, "canonical value mismatch")
        check_rule(sentinel, sentinel["quality"], example)
        fallbacks += int(sentinel["fallback"])
        if signal in MAPPED:
            point = next(projections, None)
            require(point is not None, f"missing projection at {seq}")
            check_projection(point, seq, signal, diag, known, invalid, stale)
            projected += 1
    require(next(projections, None) is None, "extra projection")
    return dict(scope="local_offline_replay", published=count, ipc=collector["ipc"],
                independent_observers=5, verified=True, projected=projected,
                reference="bundled_example" if example else "reader_consistency",
                fallbacks=fallbacks, degraded=fallbacks > 0)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--example", action="store_true", help="check the bundled four-frame example")
    args = parser.parse_args()
    print(json.dumps(verify(args.directory, example=args.example), indent=2))
