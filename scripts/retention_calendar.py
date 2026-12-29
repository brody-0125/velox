#!/usr/bin/env python3
"""Exercise a finite number of real commits with hourly *event labels*.

The synthetic calendar crosses leap day and year boundaries. The database sees
no simulated system time and has no age-based deletion or rollover.
"""
import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import retention_store as store

START = int(datetime(2028, 1, 1, tzinfo=timezone.utc).timestamp()) * 10**9
HOUR = 3_600 * 10**9
CLIENT = store.digest(b"velox/synthetic-calendar/v1")


def sample(hour):
    return store.wire_for(hour, START + hour * HOUR, hour * HOUR)


def verify(root, pin):
    head, size, rows = store.verify_snapshot(root, pin)
    store.require(len(rows) == store.MAX_ROWS, "incomplete calendar")
    # Rebuild the expected sequence from inputs, independently of the database.
    previous = store.GENESIS
    for hour, (ident, record) in enumerate(rows.items()):
        wire = sample(hour)
        previous, receipt = store.commit(previous, hour + 1, ident, wire, CLIENT)
        store.require(record["wire_sha256"] == store.digest(wire)
                      and record["response_sha256"] == store.digest(receipt), "calendar mismatch")
    store.require(head == (len(rows), previous), "unexpected calendar head")
    return {"snapshot_sha256": pin, "chain_sha256": previous, "batches": len(rows),
            "spans": len(rows) * 2, "wire_bytes": size, "synthetic_hours": len(rows) - 1}


def exercise(out):
    start = time.monotonic_ns()
    out.mkdir(mode=0o700)
    current = out / "primary"
    last = store.MAX_ROWS - 1
    hours = sorted({last, *(d * 24 for d in (1, 7, 30, 90, 180, 365, 366, 540) if d * 24 < last)})
    anchor = None
    first = None
    checks = []
    for hour in hours:
        with store.open_archive(current, create=anchor is None, checkpoint=anchor) as archive:
            for index in range(archive.checkpoint[0], hour + 1):
                wire = sample(index)
                receipt = archive.retain(store.delivery_id(wire), wire, CLIENT)
                if index == 0:
                    first = receipt
            # Exact duplicate even at capacity must not allocate a new row.
            before = archive.checkpoint
            duplicate = archive.retain(store.delivery_id(sample(0)), sample(0), CLIENT)
            store.require(first == duplicate and archive.checkpoint == before, "lost duplicate barrier")
            if hour == last:
                extra = sample(hour + 1)
                try:
                    archive.retain(store.delivery_id(extra), extra, CLIENT)
                except OverflowError:
                    pass
                else:
                    raise RuntimeError("accepted beyond capacity")
            backup = out / f"hour-{hour}"
            pin = archive.snapshot(backup)
        anchor, _, inventory = store.verify_snapshot(backup, pin)
        store.require(anchor == before and len(inventory) == hour + 1, "checkpoint mismatch")
        checks.append({"hour": hour, "committed": hour + 1, "chain_sha256": anchor[1],
                       "snapshot_sha256": pin, "first_receipt_unchanged": True})
        print(json.dumps(checks[-1]), flush=True)
        if hour == 180 * 24:
            current = out / "restored"
            store.require(store.restore_snapshot(backup, pin, current) == anchor, "restore mismatch")
    with store.open_archive(current, checkpoint=anchor) as reopened:
        store.require(reopened.checkpoint == anchor, "changed after capacity refusal")
    final = verify(backup, pin)
    result = {"scope": "synthetic event timestamps only", "elapsed_ns": time.monotonic_ns() - start,
              "release": "HOLD", "real_duration_proven": False, "capacity_refused": True,
              "start": "2028-01-01T00:00:00Z", "checkpoints": checks, **final}
    (out / "calendar.json").write_bytes(store.canonical(result) + b"\n")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--verify-sha256", help="verify a closed final snapshot instead of creating a run")
    args = parser.parse_args()
    print(json.dumps(verify(args.directory, args.verify_sha256) if args.verify_sha256
                     else exercise(args.directory), sort_keys=True))
