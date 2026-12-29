"""Observe NTS under a bounded, private netem delay via test-time-retention.sh."""
from pathlib import Path
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import retention_store as store
import time_retention_replay as replay


def observe(delay):
    replay.OUT.mkdir(mode=0o700)
    with store.open_archive(replay.ROOT, create=True):
        pass

    def suitable(sample):
        data = sample["evidence"]
        return data and data["nts_authenticated"] and data["last_polls_received"]

    def first():
        report = replay.clock()
        return report if suitable(report) else None

    with replay.client():
        rows = [replay.wait_for(first, "authenticated sample", 45)]
        for _ in range(59):
            time.sleep(.25)
            rows.append(replay.clock())
        (replay.OUT / "samples.jsonl").write_bytes(b"".join(store.canonical(r) + b"\n" for r in rows))
        estimates = [s["evidence"]["estimated_error_ns"] for s in rows if suitable(s)]
        trusted = sum(s["time_trusted"] for s in rows)
        low = delay == 5
        store.require(trusted > 0 if low else trusted == 0 and min(estimates) > 50_000_000,
                      "delay did not demonstrate the expected budget boundary")
        with replay.receiver(replay.ROOT):
            result = replay.attempt(12, "accepted" if low else "local-only", recheck=True)
        with store.open_archive(replay.ROOT) as archive:
            count = len(archive.records)
        store.require(count == int(low), "unexpected delivery under delay")
        checked = replay.checkpoint(replay.ROOT, "saved", None)[0] if low else None
        if low:
            store.require(checked["accepted_matched"] == 1 and not checked["unknown_absent"]
                          and not checked["unknown_stored"], "unresolved delay probe")
    return {"scope": "isolated loopback netem", "release": "HOLD", "delay_ms": delay,
            "observations": len(rows), "authenticated_recent_poll": len(estimates), "trusted": trusted,
            "minimum_estimate_ns": min(estimates), "result": result["result"], "committed": count,
            "archive": checked}


if __name__ == "__main__":
    binary, out, delay_ms = sys.argv[1:]
    store.require(delay_ms in {"5", "75"}, "unexpected delay")
    replay.BIN, replay.OUT = Path(binary).absolute(), Path(out).absolute()
    replay.ROOT = replay.OUT / "archive"
    replay.setup()
    with replay.upstream():
        data = store.canonical(observe(int(delay_ms)))
    (replay.OUT / "report.json").write_bytes(data + b"\n")
    print(data.decode())
