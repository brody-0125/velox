#!/usr/bin/env python3
"""Measure the query window of a real Jaeger instance after a delayed Collector restore."""
import argparse
from http.client import HTTPSConnection
import json
import os
from pathlib import Path
import secrets
import shutil
import signal
import socket
import ssl
import sys
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import test_jaeger_retention as jaeger
from test_otel_recovery import CONFIG, HELPER, OTEL, PYTHON, docker

N, SECOND = jaeger.BATCHES, jaeger.SECOND
RUN = ["python", "-I", "/tests/test_collector_jaeger.py", "--fixture"]


def submit(offset):
    import retention_store as store
    import otel_recovery_fixture as queue
    tls = ssl.create_default_context(cafile=queue.IN / "ca.pem")
    tls.load_cert_chain(queue.IN / "client.pem", queue.IN / "client.key")
    stamp = time.time_ns() // 1000 * 1000
    for i in range(offset, offset + N):
        conn = HTTPSConnection("127.0.0.1", port=4318, context=tls, timeout=5)
        try:
            conn.request("POST", "/v1/traces", store.wire_for(i, stamp, i), {"Content-Type": "application/json"})
            reply = conn.getresponse()
            store.require(reply.status == 200 and json.loads(reply.read(1024)) in ({}, {"partialSuccess": {}}),
                          "collector admission failed")
        finally:
            conn.close()
    return stamp


def fixture(action, first=0, second=0):
    import retention_store as store
    import otel_recovery_fixture as queue
    from time_retention_replay import wait_for
    os.umask(0o077)
    store.require({name for _, name in socket.if_nameindex()} == {"lo"}, "network isolation")
    if action == "start":
        queue.provision()
        for f in ("listener.key", "listener.pem", "ca.pem"):
            shutil.copyfile(queue.OUT / f, Path("/listener/replay") / f)
        (queue.ROOT / "ready").touch()
        signal.pause()
        return
    if action == "ready":
        wait_for((queue.ROOT / "ready").exists, "certificate setup")
    elif action in ("queued", "fresh"):
        def listening():
            try:
                with socket.create_connection(("127.0.0.1", 4318), timeout=1):
                    return True
            except ConnectionRefusedError:
                return False
        wait_for(listening, "collector")
        if action == "queued":
            first = submit(0)
        else:
            second = submit(N)
    elif action == "drain":
        for i in range(2*N if second else N):
            wait_for(lambda: jaeger.request(16686, f"/api/traces/{1:016x}{i:016x}")[0] == 200,
                     "queued trace visibility", 45)
        action = "check"
    elif action == "window":
        # Observe either result at the event-age boundary. The write time
        # and the event time deliberately differ by multiple hours.
        action = "expired" if jaeger.request(16686, f"/api/traces/{1:016x}{0:016x}")[0] == 404 else "check"
    if action in ("check", "expired"):
        jaeger.fixture(action, first, second)
    else:
        store.require(action in ("ready", "queued", "fresh", "clock"), "unknown fixture action")
        print(json.dumps(dict(active=time.monotonic_ns(), boot=time.clock_gettime_ns(time.CLOCK_BOOTTIME),
                              wall=time.time_ns(), first=first, second=second)))


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def check_window(rows, hold, ttl):
    """Bound the first write between the empty query and the confirmed drain."""
    labels = ["admission", "stopped", "offline-end", "empty", "restored", "after-restart",
              "new-admission", "second", "after-event-age", "before-restored-expiry",
              "after-restored-expiry", "after-second-restart"]
    marks = [r for r in rows if r["label"] not in ("timer", "hourly")]
    require([r["label"] for r in marks] == labels, "incomplete trace history")
    m = dict(zip(labels, marks))
    clocks = ("active_ns", "boot_ns", "wall_ns")
    require(all(a[k] < b[k] for a, b in zip(rows, rows[1:]) for k in clocks), "clock discontinuity")
    require(min(m["offline-end"][k] - m["stopped"][k] for k in clocks) >= hold * SECOND, "short hold")
    for key, counts in (("empty", [0]), ("restored", [N]), ("after-restart", [N]),
                        ("second", [N, N]), ("after-restored-expiry", [0, N]), ("after-second-restart", [0, N])):
        require(m[key]["visible"] == counts, "unexpected stored traces")
    for i, row in enumerate(marks):
        age = row["event_age_ns"]
        require(len(age) == (1 if i < 6 else 2) and age[0] == row["wall_ns"] + marks[0]["event_age_ns"][0],
                "old event time changed")
        if len(age) == 2:
            fresh = m["new-admission"]
            require(0 <= age[1] == row["wall_ns"] - fresh["wall_ns"] + fresh["event_age_ns"][1] < ttl * SECOND,
                    "new event time changed or expired")
    require(m["second"]["event_age_ns"][0] < ttl * SECOND, "missed comparison before event age limit")
    for label in ("after-event-age", "before-restored-expiry"):
        row = m[label]
        require(row["event_age_ns"][0] > ttl * SECOND > row["wall_ns"] - m["empty"]["wall_ns"],
                "missed interval between event age and restored age")
        require(row["visible"] in ([0, N], [N, N]), "partial cohort")
    require(m["after-event-age"]["visible"][0] >= m["before-restored-expiry"]["visible"][0],
            "expired cohort returned")
    require(min(m["after-restored-expiry"][k] - m["restored"][k] for k in clocks) >= ttl * SECOND,
            "missed comparison after confirmed drain")


def exercise(hold, ttl, pull=False):
    require(60 <= hold <= ttl // 3 and ttl <= 64800, "require 60 s <= hold <= TTL/3 and TTL <= 18 h")
    for image in (PYTHON, OTEL, jaeger.JAEGER):
        if pull:
            docker("pull", "--platform=linux/amd64", image)
        docker("image", "inspect", "--format", "{{.Id}}", image)
    name = "velox-window-" + secrets.token_hex(8)
    opts = ["--pull=never", "--platform=linux/amd64", "--read-only", "--cap-drop=ALL",
            "--security-opt=no-new-privileges", "--pids-limit=128", "--memory=384m",
            "--label", f"velox-test={name}"]
    volumes, containers, files, checks = {}, [], [], []
    for file in ("test_collector_jaeger.py", "test_jaeger_retention.py", "test_otel_recovery.py",
                 "otel_recovery_fixture.py", "retention_store.py", "time_retention_replay.py"):
        files.extend(["--mount", f"type=bind,src={HERE / file},dst=/tests/{file},readonly"])

    def mount(key, target=None, ro=False):
        return ["--mount", f"type=volume,src={volumes[key]},dst=/{target or key}" + (",readonly" if ro else "")]

    def start(network, *args):
        cid = docker("run", "-d", *opts, "--user=10001:10001", "--network", network, *args)
        containers.append(cid)
        return cid

    def kill(cid):
        docker("kill", "--signal=KILL", cid)
        require(docker("inspect", "--format", "{{.State.ExitCode}}", cid) == "137", "termination unobserved")

    def collector(volume):
        return start(network, *mount("collector", ro=True), *mount(volume, "queue"),
                     "--mount", f"type=bind,src={CONFIG},dst=/config.yaml,readonly", OTEL, "--config=/config.yaml")

    def receiver():
        return start(network, *mount("badger"), *mount("listener", ro=True), "--env=SPAN_STORAGE_TYPE=badger",
                     jaeger.JAEGER, "--badger.ephemeral=false", "--badger.directory-key=/badger/replay/key",
                     "--badger.directory-value=/badger/replay/data", f"--badger.span-store-ttl={ttl}s",
                     "--query.http-server.host-port=127.0.0.1:16686", "--collector.otlp.enabled=true",
                     "--collector.otlp.http.host-port=127.0.0.1:14318", "--collector.otlp.http.tls.enabled",
                     "--collector.otlp.http.tls.cert=/listener/replay/listener.pem",
                     "--collector.otlp.http.tls.key=/listener/replay/listener.key",
                     "--collector.otlp.http.tls.client-ca=/listener/replay/ca.pem")

    def transfer(*args):
        return json.loads(docker("run", "--rm", *opts, "--network=none", "--user=10001:10001",
                                 *mount("queue", ro=True), *mount("restored"), *files, PYTHON, *HELPER, *args))

    origin = current = None

    def inspect(label, action):
        nonlocal origin, current
        stamps = [str(current[k] if current else 0) for k in ("first", "second")]
        current = json.loads(docker("exec", host, *RUN, action, *stamps))
        if origin is None:
            origin = current
        age = [current["wall"] - current[k] for k in ("first", "second") if current[k]]
        elapsed = {k+"_ns": current[k] - origin[k] for k in ("active", "boot", "wall")}
        row = dict(label=label, visible=current.get("counts"), event_age_ns=age, **elapsed)
        checks.append(row)
        print(json.dumps(row), file=sys.stderr, flush=True)
        return current

    def wait(started, seconds, action):
        while (left := seconds - min(current[k] - started[k] for k in ("active", "boot", "wall")) / SECOND) > 0:
            time.sleep(min(left, 3600))
            inspect("hourly" if left > 3600 else "timer", action if left > 3600 else "clock")

    try:
        mounts = []
        for key in ("backend", "collector", "listener", "queue", "restored", "badger"):
            vol = docker("volume", "create", "--label", f"velox-test={name}", name+"-"+key)
            require(vol == name+"-"+key and docker("volume", "inspect", "--format",
                    '{{ index .Labels "velox-test" }}', vol) == name, "unexpected volume")
            volumes[key] = vol
            mounts.extend(mount(key))
        docker("run", "--rm", *opts, "--network=none", "--cap-add=CHOWN", *mounts, PYTHON,
               "python", "-I", "-c", "import os,sys\nfor p in sys.argv[1:]:\n"
               " os.mkdir(p,0o700)\n os.chown(p,10001,10001)", *("/"+k+"/replay" for k in volumes))
        host = start("none", *mount("backend"), *mount("collector"), *mount("listener"), *files, PYTHON, *RUN, "start")
        network = "container:" + host
        docker("exec", host, *RUN, "ready")
        first = collector("queue")
        inspect("admission", "queued")
        deadline = time.monotonic() + 20
        while "connection refused" not in docker("logs", first).lower():
            require(time.monotonic() < deadline, "backend refusal not observed")
            time.sleep(.3)
        kill(first)
        pin = transfer("inspect")
        print(json.dumps(dict(queue_pin=pin)), file=sys.stderr, flush=True)
        stopped = inspect("stopped", "clock")
        wait(stopped, hold, "clock")
        inspect("offline-end", "clock")
        require(transfer("restore", pin["sha256"]) == pin, "offline restore mismatch")
        receiver_id = receiver()
        empty = inspect("empty", "expired")
        collector("restored")
        drained = inspect("restored", "drain")
        kill(receiver_id)
        receiver_id = receiver()
        inspect("after-restart", "check")
        wait(drained, ttl // 3, "check")
        inspect("new-admission", "fresh")
        inspect("second", "drain")
        margin = min(hold // 4, 300)
        wait(origin, ttl + margin, "window")
        inspect("after-event-age", "window")
        wait(empty, ttl - margin, "window")
        inspect("before-restored-expiry", "window")
        wait(drained, ttl + margin, "window")
        inspect("after-restored-expiry", "expired")
        kill(receiver_id)
        receiver()
        inspect("after-second-restart", "expired")
        check_window(checks, hold, ttl)
        return dict(scope="isolated Collector to Jaeger", release="HOLD", verified_erasure=False,
                    images=[OTEL, jaeger.JAEGER, PYTHON], mtls_hops=2, queue_pin=pin,
                    offline_seconds=hold, ttl_seconds=ttl, new_volume_verified=True, jaeger_restarts=2,
                    traces_per_cohort=N, spans_per_trace=2, checks=checks)
    finally:
        for cid in reversed(containers):
            docker("container", "rm", "--force", cid, check=False)
        for vol in volumes.values():
            docker("volume", "rm", vol)


if __name__ == "__main__":
    if len(sys.argv) >= 3 and sys.argv[1] == "--fixture":
        fixture(sys.argv[2], *map(int, sys.argv[3:]))
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--pull", action="store_true")
        parser.add_argument("--hold-seconds", type=int, default=60)
        parser.add_argument("--ttl-seconds", type=int, default=180)
        args = parser.parse_args()
        print(json.dumps(exercise(args.hold_seconds, args.ttl_seconds, args.pull), sort_keys=True))
