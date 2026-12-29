#!/usr/bin/env python3
"""Isolated test of query visibility across a Jaeger Badger restart and a real TTL boundary."""
import argparse
from http.client import HTTPConnection
import json
from pathlib import Path
import secrets
import socket
import sys
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
JAEGER = "jaegertracing/all-in-one@sha256:ab6f1a1f0fb49ea08bcd19f6b84f6081d0d44b364b6de148e1798eb5816bacac"
BATCHES = 32
SECOND = 1_000_000_000


def request(port, path, body=None):
    conn = HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        conn.request("GET" if body is None else "POST", path, body, {"Content-Type": "application/json"})
        response = conn.getresponse()
        payload = response.read(65537)
        if len(payload) > 65536:
            raise ValueError("oversized response")
        return response.status, payload
    finally:
        conn.close()


def fixture(action, first, second):
    """Run only inside an isolated Linux network shared with one synthetic Jaeger."""
    import retention_store as store
    store.require({s for _, s in socket.if_nameindex()} == {"lo"}, "network isolation")
    until = time.monotonic() + 45
    while True:
        try:
            if request(14269, "/")[0] == 200:
                break
        except OSError:
            pass
        if time.monotonic() > until:
            raise RuntimeError("Jaeger startup")
        time.sleep(.2)
    store.require(action in ("submit", "check", "expired"), "unknown action")
    issued = action == "submit"
    if issued:
        base = time.time_ns() // 1000 * 1000
        start = BATCHES if first else 0
        for seq in range(start, start + BATCHES):
            status, payload = request(4318, "/v1/traces", store.wire_for(seq, base, seq))
            store.require(status == 200 and json.loads(payload) in ({}, {"partialSuccess": {}}),
                          "OTLP admission failed")
        if first:
            second = base
        else:
            first = base

    def visible(seq, stamp):
        status, payload = request(16686, f"/api/traces/{1:016x}{seq:016x}")
        doc = json.loads(payload)
        if status == 404:
            store.require(not doc.get("data") and doc["errors"][0]["code"] == 404, "unexpected miss")
            return False
        store.require(status == 200 and not doc.get("errors") and len(doc["data"]) == 1,
                      "unexpected query response")
        trace = doc["data"][0]
        ident = (1 << 64) + seq
        store.require(int(trace["traceID"], 16) == ident and len(trace["spans"]) == 2, "wrong trace")
        store.require({int(s["spanID"], 16) for s in trace["spans"]} == {1, 2}, "span identity")
        for s in trace["spans"]:
            tags = {tag["key"]: tag["value"] for tag in s["tags"]}
            store.require(int(s["traceID"], 16) == ident and s["operationName"] == "retention_probe"
                          and s["startTime"] == stamp // 1000 and s["duration"] == 0
                          and trace["processes"][s["processID"]]["serviceName"] == "velox-platform"
                          and tags["velox.signal.canon"] == "lab_counter"
                          and tags["velox.time.trusted"] is True and tags["velox.boot_time_ns"] == seq,
                          "stored span mismatch")
        return True

    counts = []
    for offset, stamp in enumerate((first, second)):
        if stamp:
            expected = offset == 1 or action != "expired"
            for i in range(BATCHES):
                while True:
                    found = visible(offset * BATCHES + i, stamp)
                    if found == expected:
                        break
                    if not issued or time.monotonic() > until:
                        raise RuntimeError("unexpected trace visibility")
                    time.sleep(.1)
            counts.append(BATCHES if expected else 0)
    print(json.dumps({"counts": counts, "first": first, "second": second, "active": time.monotonic_ns(),
                      "boot": time.clock_gettime_ns(time.CLOCK_BOOTTIME), "wall": time.time_ns()}))


def exercise(ttl, pull):
    from test_otel_recovery import PYTHON, docker
    for image in (PYTHON, JAEGER):
        if pull:
            docker("pull", "--platform=linux/amd64", image)
        docker("image", "inspect", "--format", "{{.Id}}", image)
    scope = "velox-jaeger-" + secrets.token_hex(8)
    opts = ["--pull=never", "--platform=linux/amd64", "--read-only", "--cap-drop=ALL",
            "--security-opt=no-new-privileges", "--pids-limit=128", "--memory=384m",
            "--label", f"velox-test={scope}"]
    volume = docker("volume", "create", "--label", f"velox-test={scope}", scope)
    if volume != scope or docker("volume", "inspect", "--format",
            '{{ index .Labels "velox-test" }}', volume) != scope:
        raise RuntimeError("unexpected test volume")
    storage = ["--mount", f"type=volume,src={volume},dst=/badger"]
    containers = []
    marks = []
    start = current = None

    def launch():
        cid = docker("run", "-d", *opts, "--network=none", "--user=10001:10001", *storage,
                     "--env=SPAN_STORAGE_TYPE=badger", JAEGER, "--badger.ephemeral=false",
                     "--badger.directory-key=/badger/replay/key", "--badger.directory-value=/badger/replay/data",
                     f"--badger.span-store-ttl={ttl}s", "--collector.otlp.enabled=true",
                     "--collector.otlp.http.host-port=127.0.0.1:4318", "--query.http-server.host-port=127.0.0.1:16686")
        containers.append(cid)

    def restart():
        docker("kill", "--signal=KILL", containers[-1])
        if docker("inspect", "--format", "{{.State.ExitCode}}", containers[-1]) != "137":
            raise RuntimeError("Jaeger termination not observed")
        launch()

    def check(label, action="check"):
        nonlocal start, current
        files = []
        for file in (Path(__file__).name, "retention_store.py"):
            files.extend(["--mount", f"type=bind,src={HERE / file},dst=/test/{file},readonly"])
        current = json.loads(docker("run", "--rm", *opts, "--user=10001:10001", *files,
                                    "--network", f"container:{containers[-1]}", PYTHON, "python", "-I",
                                    f"/test/{Path(__file__).name}", "--fixture", action,
                                    str(current["first"] if current else 0), str(current["second"] if current else 0)))
        if not start:
            start = current
        elapsed = {f"{clock}_ns": current[clock] - start[clock] for clock in ("active", "boot", "wall")}
        age = [current["wall"] - current[k] for k in ("first", "second") if current[k]]
        row = dict(label=label, visible=current["counts"], event_age_ns=age, **elapsed)
        marks.append(row)
        print(json.dumps(row), file=sys.stderr, flush=True)

    def wait_until(seconds):
        while (left := seconds - (current["active"] - start["active"]) / SECOND) > 0:
            time.sleep(min(left, 3600))
            if left <= 3600:
                return
            check("hourly")

    try:
        docker("run", "--rm", *opts, "--network=none", "--cap-add=CHOWN", *storage, PYTHON,
               "python", "-I", "-c", "import os; os.mkdir('/badger/replay',0o700); os.chown('/badger/replay',10001,10001)")
        launch()
        check("initial", "submit")
        restart()
        check("after-kill")
        wait_until(ttl // 2)
        check("second", "submit")
        margin = min(300, ttl // 6)
        wait_until(ttl - margin)
        check("before-expiry")
        if current["wall"] >= current["first"] + ttl * SECOND:
            raise RuntimeError("missed pre-expiry check")
        wait_until(ttl + margin)
        check("after-expiry", "expired")
        if current["wall"] < current["first"] + ttl * SECOND:
            raise RuntimeError("early loss of query visibility")
        restart()
        check("after-second-kill", "expired")
        if (min(current[k] - start[k] for k in ("boot", "active", "wall")) < ttl * SECOND
                or current["wall"] >= current["second"] + ttl * SECOND):
            raise RuntimeError("missed observed interval")
        return {"scope": "isolated Jaeger query visibility only", "release": "HOLD",
                "verified_erasure": False, "ttl_seconds": ttl, "jaeger": JAEGER, "fixture": PYTHON,
                "traces_per_cohort": BATCHES, "spans_per_trace": 2, "sigkill_restarts": 2, "checks": marks}
    except Exception:
        if containers:
            print(docker("logs", "--tail", "8", containers[-1], check=False), file=sys.stderr)
        raise
    finally:
        for cid in reversed(containers):
            docker("container", "rm", "--force", cid, check=False)
        docker("volume", "rm", volume)


if __name__ == "__main__":
    if len(sys.argv) == 5 and sys.argv[1] == "--fixture":
        fixture(sys.argv[2], int(sys.argv[3]), int(sys.argv[4]))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--pull", action="store_true")
        parser.add_argument("--ttl-seconds", type=int, default=180)
        args = parser.parse_args()
        if not 120 <= args.ttl_seconds <= 64800:
            parser.error("TTL must be in 120..64800 seconds")
        print(json.dumps(exercise(args.ttl_seconds, args.pull), sort_keys=True))
