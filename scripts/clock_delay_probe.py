"""Observe NTS under a bounded, private netem delay via test-time-retention.sh."""
from pathlib import Path
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import retention_store as store
import time_retention_replay as probe


def exercise(delay):
    probe.setup()
    probe.OUT.mkdir(mode=0o700)
    with store.open_archive(probe.ROOT, create=True):
        pass

    def suitable(sample):
        data = sample["evidence"]
        return data and data["nts_authenticated"] and data["last_polls_received"]

    def first():
        report = probe.clock()
        return report if suitable(report) else None

    with probe.upstream(), probe.client():
        rows = [probe.wait_for(first, "authenticated sample", 45)]
        for _ in range(59):
            time.sleep(.25)
            rows.append(probe.clock())
        (probe.OUT / "samples.jsonl").write_bytes(b"".join(store.canonical(r) + b"\n" for r in rows))
        estimates = [s["evidence"]["estimated_error_ns"] for s in rows if suitable(s)]
        trusted = sum(s["time_trusted"] for s in rows)
        low = delay == 5
        store.require(trusted > 0 if low else trusted == 0 and min(estimates) > 50_000_000,
                      "delay did not demonstrate the expected budget boundary")
        with probe.receiver(probe.ROOT):
            result = probe.attempt(12, "accepted" if low else "local-only", recheck=True)
        with store.open_archive(probe.ROOT) as archive:
            count = len(archive.records)
        store.require(count == int(low), "unexpected delivery under delay")
        checked = probe.checkpoint(probe.ROOT, "saved", None)[0] if low else None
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
    probe.BIN, probe.OUT = Path(binary).absolute(), Path(out).absolute()
    probe.ROOT = probe.OUT / "archive"
    data = store.canonical(exercise(int(delay_ms)))
    (probe.OUT / "report.json").write_bytes(data + b"\n")
    print(data.decode())
