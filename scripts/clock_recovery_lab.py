"""Exercise a real outage and cold restore in test-time-retention.sh's private namespace."""
from contextlib import ExitStack
import json
from pathlib import Path
import signal
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import clock_sources_lab as pair
import lab_retention as store
import time_retention_lab as lab

BOTH_STOPPED = (1, 2, 3, 5, 10, 15, 30, 60, 90, 120, 150, 180, 210, 240, 270, 295, 299, 300, 301, 305, 330, 360)
ONE_RESUMED = (1, 2, 5, 10, 20, 30, 45, 60)


def record(log, row):
    log.write(store.canonical(row) + b"\n")
    log.flush()


def observe(log, phase, schedule, base):
    start = time.monotonic_ns()
    boot = time.clock_gettime_ns(time.CLOCK_BOOTTIME)
    for index, seconds in enumerate(schedule):
        due = start + seconds * 10**9
        while (left := due - time.monotonic_ns()) > 0:
            time.sleep(left / 1e9)
        state = pair.sources()
        row = dict(phase=phase, target_s=seconds, active_ns=time.monotonic_ns()-start,
                   boot_ns=time.clock_gettime_ns(time.CLOCK_BOOTTIME)-boot,
                   states=[state[ip] for ip in (pair.PRIMARY, pair.PARTNER)], read=lab.clock())
        # A pause is not immediately observable. Probe only after several polls.
        if phase == "one_resumed" or seconds >= 5:
            row["probe"] = lab.send(base+index, recheck=True, timeout=lab.SOAK_WATCHDOG)
        record(log, row)
        if "probe" in row:
            store.require(not row["read"]["time_trusted"] and row["probe"]["result"] == "local-only",
                          "unexpected grant during two-source outage")


def pause(first, second):
    # Only signal the two child processes launched in this namespace.
    with (lab.OUT / "readings.jsonl").open("xb") as log:
        try:
            first.send_signal(signal.SIGSTOP)
            second.send_signal(signal.SIGSTOP)
            observe(log, "both_stopped", BOTH_STOPPED, 3000)
            first.send_signal(signal.SIGCONT)
            observe(log, "one_resumed", ONE_RESUMED, 4000)
        finally:
            first.send_signal(signal.SIGCONT)
            second.send_signal(signal.SIGCONT)


def await_pair():
    start = time.monotonic_ns()
    limit = 120 * 10**9
    with (lab.OUT / "recovery.jsonl").open("xb") as log:
        while True:
            ready = pair.paired()
            elapsed = time.monotonic_ns() - start
            matched = ready is not None and elapsed <= limit
            record(log, {"active_ns": elapsed, "pair_confirmed": matched})
            if matched:
                return {"active_ns": elapsed, "pair_confirmed": True, "reading": ready[0]}
            if elapsed >= limit:
                return {"active_ns": elapsed, "pair_confirmed": False}
            time.sleep(.5)


def reject_long_write():
    # Exceed the entire 3 s continuity budget, even with a new measurement.
    for seq in range(5000, 5010):
        start = time.monotonic_ns()
        result = json.loads(lab.run("strace", "-qq", "-e", "trace=fsync", "-o", "/dev/null",
                                    "--inject=fsync:delay_exit=3350ms:when=1",
                                    *lab.sender_command(seq, recheck=True), cwd=lab.OUT,
                                    timeout=lab.SOAK_WATCHDOG))
        active = time.monotonic_ns() - start
        if result["result"] == "expired-after-stage":
            store.require(active >= 3_350_000_000, "missing storage delay")
            return dict(result, active_ns=active)
        store.require(result["result"] in ("local-only", "expired"), "invalid long write outcome")
    raise RuntimeError("no staged long write")


def exercise(mode):
    store.require(mode in ("wait", "restart"), "unknown recovery mode")
    pair.setup_peer()
    with pair.reference(True) as first, pair.reference(False) as second, ExitStack() as services:
        client = services.enter_context(pair.paired_client())
        lab.wait_for(pair.paired, "two authenticated sources", 45)
        with lab.receiver(lab.ROOT):
            initial = lab.attempt(29, "accepted", recheck=True)
        store.require(initial["evidence"]["sources"] == 2, "missing initial pair")
        early, anchor = lab.checkpoint(lab.ROOT, "early", None)
        with lab.receiver(lab.ROOT, anchor):
            pause(first, second)
        middle, current = lab.checkpoint(lab.ROOT, "middle", anchor)
        store.require(anchor == current and first.poll() is None and second.poll() is None,
                      "archive changed or source process stopped")
        target = lab.OUT / "restored"
        restored = store.restore_snapshot(lab.OUT / "middle", middle["snapshot_sha256"], target)
        store.require(restored == current, "recovery point changed")
        if mode == "restart":
            lab.stop_daemon(client)
            services.enter_context(pair.paired_client())
        recovery = await_pair()
        result = {"release": "HOLD", "independent_utc": False, "mode": mode, "early": early,
                  "middle": middle, "initial": initial, "recovery": recovery,
                  "automatic_replay": False, "restored_prefix_matched": True}
        if recovery["pair_confirmed"]:
            with lab.receiver(target, restored):
                result["long_write"] = reject_long_write()
                result["resumed"] = lab.attempt(51, "accepted", recheck=True, slow_sync=True)
            store.require(result["resumed"]["evidence"]["sources"] == 2, "incomplete recovery")
        final, _ = lab.checkpoint(target, "final", restored)
        expected = 2 if recovery["pair_confirmed"] else 1
        store.require(final["accepted_matched"] == final["committed"] == expected
                      and final["unknown_absent"] == final["unknown_stored"] == 0
                      and final["clock_expired"] >= middle["clock_expired"] + expected - 1,
                      "unresolved recovery inventory")
        return dict(result, final=final)


if __name__ == "__main__":
    binary, out, policy = sys.argv[1:]
    lab.BIN, lab.OUT = Path(binary).absolute(), Path(out).absolute()
    lab.ROOT = lab.OUT / "archive"
    report = exercise(policy)
    (lab.OUT / "report.json").write_bytes(store.canonical(report) + b"\n")
    print(json.dumps(report))
    if not report["recovery"]["pair_confirmed"]:
        raise SystemExit(2)
