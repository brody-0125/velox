"""Read-only audit of a completed private Linux time and retention run."""
import argparse
from collections import Counter
import json
import math
import os
from pathlib import Path
import sqlite3
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import retention_store as store
from retention_store import require

NANO = 1_000_000_000
FIRST_TIMED_PROBE = 100
STATES = {"accepted", "local-only", "expired", "expired-after-stage", "no-receipt"}


def unique(pairs):
    require(len(dict(pairs)) == len(pairs), "duplicate key")
    return dict(pairs)


def count(value):
    require(type(value) is int and 0 <= value < 2**64, "invalid counter")
    return value


def check_admission(row):
    """Recompute the recorded initial bound. Private clock continuity stays on the sender."""
    evidence = row["evidence"]
    staged = row["result"] in ("accepted", "expired-after-stage", "no-receipt")
    if evidence is None:
        require(not staged, "staged without clock evidence")
        return
    tracking = (count(evidence["correction_ns"]) + (count(evidence["root_delay_ns"]) + 1) // 2
                + count(evidence["root_dispersion_ns"]))
    bracket = count(evidence["bracket_ns"])
    bound = max(tracking, count(evidence["max_source_error_ns"])) + bracket + 3
    require(count(evidence["estimated_error_ns"]) == bound, "inconsistent clock estimate")
    if staged:
        require(evidence["nts_authenticated"] is True and evidence["last_polls_received"] is True
                and 1 <= count(evidence["sources"]) <= 8
                and count(evidence["reference_age_ns"]) <= 300*NANO
                and count(evidence["oldest_sample_upper_ns"]) <= 300*NANO
                and bracket <= 100_000_000 and bound <= 50_000_000,
                "staged outside recorded clock policy")


def check_series(rows, summary, seconds):
    period = min(60, max(1, seconds // 10))
    require(count(summary["period_seconds"]) == period and count(summary["watchdog_seconds"]) == 120,
            "unexpected observation period or watchdog")
    active = count(summary["active_ns"])
    require(min(active, count(summary["boottime_ns"])) >= seconds * NANO,
            "incomplete observation")
    previous = elapsed = 0
    for row in rows:
        due = count(row["scheduled_seconds"])
        observed = row["elapsed_seconds"]
        require(previous < due <= seconds and type(observed) in (float, int)
                and math.isfinite(observed) and observed >= due and observed > elapsed
                and observed <= active / NANO + .001, "out of order sample")
        require(row["result"] in STATES and count(row["process_ns"]) > 0, "unexpected sample")
        check_admission(row)
        previous, elapsed = due, observed
    require(rows and elapsed >= seconds, "missing last observation")
    require(count(summary["slowest_process_ns"]) == max(r["process_ns"] for r in rows)
            and count(summary["over_12_seconds"]) == sum(r["process_ns"] > 12*NANO for r in rows),
            "wrong probe durations")
    # For runs of at least three hours the blocks are whole hours and the
    # period is one minute. Short tests may add samples at partial boundaries.
    if seconds >= 10800 and seconds % 3600 == 0:
        require(all(r["scheduled_seconds"] % period == 0 for r in rows)
                and len(rows) + count(summary["skipped_slots"]) == seconds // period,
                "missing or extra scheduled slots")


def check_probes(rows, start, end, new_records, entries):
    """Bind each new receiver row to the sample that could have produced it."""
    # The lab increments the sequence per actual attempt, including denials,
    # and skips no IDs when a scheduled time slot goes unused.
    stored = [record["probe"] for _, record in new_records]
    require(stored == sorted(set(stored)), "repeated or reordered probe")
    confirmed = set()
    present = set()
    for key, record in new_records:
        probe = record["probe"]
        require(FIRST_TIMED_PROBE + start <= probe < FIRST_TIMED_PROBE + end, "probe outside checkpoint")
        if entries[key]["state"] == "http-accepted":
            confirmed.add(probe)
        else:
            require(entries[key]["state"] == "delivery-unknown", "unexpected stored probe")
            present.add(probe)
    require(confirmed == {FIRST_TIMED_PROBE + i for i in range(start, end) if rows[i]["result"] == "accepted"},
            "confirmed probe mismatch")
    missing = [i for i in range(start, end) if rows[i]["result"] == "no-receipt"]
    require(present <= {FIRST_TIMED_PROBE + i for i in missing}, "unexpected unconfirmed probe")
    return [{"probe": FIRST_TIMED_PROBE + i, "scheduled_seconds": rows[i]["scheduled_seconds"],
             "present_in_snapshot": FIRST_TIMED_PROBE + i in present} for i in missing]


def verify_history(root, seconds, policy):
    """Recompute a history pin from closed files. No writes, connections or retries."""
    require(1 <= seconds <= 86400 and policy in ("single", "recheck"), "unexpected run")
    store.check_path(root, directory=True)
    require(not os.path.lexists(root / "interrupted.json"), "interrupted run")
    report = store.journal_bytes(root / "report.json")
    samples = store.journal_bytes(root / "samples.jsonl")
    data = json.loads(report, object_pairs_hook=unique)
    require(store.canonical(data) + b"\n" == report, "unexpected report encoding")
    require(data["release"] == "HOLD" and data["real_utc_accuracy"] is False
            and data["operational_retention"] is False, "unexpected scope")
    soak = data["soak"]
    summary = soak["summary"]
    require(count(summary["requested_seconds"]) == seconds
            and summary["fresh_post_stage_measurement"] is (policy == "recheck")
            and summary["original_backup_reverified"] is True
            and soak["first"]["result"] == "accepted" and count(summary["accepted"]) > 1,
            "wrong run or policy")
    check_admission(soak["first"])
    rows = [json.loads(line, object_pairs_hook=unique) for line in samples.splitlines()]
    require(b"".join(store.canonical(r) + b"\n" for r in rows) == samples,
            "unexpected sample encoding")
    check_series(rows, summary, seconds)
    block = min(3600, max(summary["period_seconds"], seconds // 3))
    ends = [*range(block, seconds, block), seconds]
    midpoint = next((x for x in ends if seconds <= 2*x and x < seconds), None)
    require(summary["restored_at_seconds"] == midpoint and len(soak["checkpoints"]) == len(ends),
            "wrong restore point or checkpoint count")

    # The report binds the backup hashes. Include the exact sender inventories
    # and minute observations too, even where two totals happen to agree.
    manifest = {"format": "velox/retention-history/v1", "report": store.digest(report),
                "samples": store.digest(samples), "journals": {}}
    initial = soak["first_archive"]
    totals = Counter({"accepted": 1, "expired-after-stage": count(initial["clock_expired"])})
    old_rows, old_journal = {}, {}
    unconfirmed = []
    index = 0
    for end, check in zip([0, *ends], [initial, *soak["checkpoints"]], strict=True):
        label = "initial" if not end else f"checkpoint-{end}"
        start = index
        if end:
            require(count(check["scheduled_seconds"]) == end, "wrong checkpoint time")
            while index < len(rows) and rows[index]["scheduled_seconds"] <= end:
                totals[rows[index]["result"]] += 1
                index += 1
            require(index > start and rows[index-1]["elapsed_seconds"] >= end,
                    "missing checkpoint observation")
        pin = check["snapshot_sha256"]
        (seq, head), size, saved = store.verify_snapshot(root / label, pin, include_probes=True)
        journal = store.journal_bytes(root / (label + ".json"))
        manifest["journals"][label] = store.digest(journal)
        inventory = json.loads(journal, object_pairs_hook=unique)
        result = store.reconcile(saved, inventory)
        entries = {item["delivery_id"]: item for group in inventory["classes"] for item in group["attempts"]}
        require(list(saved.items())[:len(old_rows)] == list(old_rows.items())
                and all(entries.get(key) == value for key, value in old_journal.items()),
                "previous receiver or sender record changed")
        if end:
            new_records = list(saved.items())[len(old_rows):]
            unconfirmed.extend(check_probes(rows, start, index, new_records, entries))
        else:
            attempts = count(soak["first"]["observations"])
            require(1 <= attempts <= 10 and seq == 1 and next(iter(saved.values()))["probe"] == attempts - 1,
                    "wrong initial probe")
        expected = dict(result, committed=seq, chain_sha256=head, snapshot_sha256=pin, wire_bytes=size)
        if end:
            expected["scheduled_seconds"] = end
        require(store.canonical(expected) == store.canonical(check), "inconsistent checkpoint")
        require(result["accepted_matched"] == totals["accepted"]
                and result["clock_expired"] == totals["expired-after-stage"]
                and result["unknown_stored"] + result["unknown_absent"] == totals["no-receipt"],
                "sample and journal counts differ")
        old_rows, old_journal = saved, entries

    for label, state in (("accepted", "accepted"), ("local_only", "local-only"), ("expired", "expired"),
                         ("expired_after_stage", "expired-after-stage"), ("lost_receipts", "no-receipt")):
        require(count(summary[label]) == totals[state], "wrong run totals")
    return dict(result, policy=policy, duration_seconds=seconds, scheduled_samples=len(rows),
                unconfirmed_samples=unconfirmed,
                snapshots=1+len(ends), history_sha256=store.digest(store.canonical(manifest)))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--seconds", type=int, required=True)
    parser.add_argument("--policy", choices=("single", "recheck"), required=True)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--capture", action="store_true", help="compute the initial pin on trusted files")
    mode.add_argument("--sha256", help="compare with a previously saved history pin")
    args = parser.parse_args()
    try:
        result = verify_history(args.root, args.seconds, args.policy)
        require(args.capture or args.sha256 == result["history_sha256"], "history pin mismatch")
    except (KeyError, TypeError, ValueError, OverflowError, OSError, RecursionError, sqlite3.Error):
        parser.exit(1, "Incomplete or inconsistent retention history\n")
    print(json.dumps(dict(result, checked_against_pin=not args.capture), sort_keys=True))
    if result["unknown_stored"] or result["unknown_absent"]:
        raise SystemExit(2)


if __name__ == "__main__":
    main()
