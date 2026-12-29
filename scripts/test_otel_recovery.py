#!/usr/bin/env python3
"""Offline Docker test of a real Collector queue with a deliberately unavailable backend."""
import argparse
import json
from pathlib import Path
import secrets
import subprocess
import sys
import time

# Linux amd64. Collector Contrib 0.132.0 and Python 3.13.16 slim-trixie.
OTEL = "otel/opentelemetry-collector-contrib@sha256:e0f565815b2b8e78eb9fdbb80f6190c921ab323aaa8ccceab3255c6d4225f4af"
PYTHON = "python@sha256:70729b46c69b4f1e97c4822c1af3df53a1476cf5ddc6c087c0c10bc3a5678c2f"
HERE = Path(__file__).resolve().parent
CONFIG = HERE.parent / "deploy" / "otel" / "retention-replay.yaml"
HELPER = ["python", "-I", "/tests/otel_recovery_fixture.py"]


def docker(*args, check=True):
    result = subprocess.run(["docker", *args], check=check, stdout=subprocess.PIPE, timeout=210,
                            stderr=subprocess.STDOUT if args[0] == "logs" else None)
    return result.stdout.decode().strip()


def observe_interval(fixture, seconds, running):
    """Use active time in the guest. Check progress at least once every hour."""
    start = json.loads(fixture("observe"))
    last = start
    samples = []
    deadline = start["active_ns"] + seconds * 10**9
    while last["active_ns"] < deadline:
        time.sleep(min(3600, (deadline - last["active_ns"]) / 1e9))
        now = json.loads(fixture("observe"))
        span = now["active_ns"] - last["active_ns"]
        if span <= 0 or now["boottime_ns"] <= last["boottime_ns"]:
            raise RuntimeError("clock discontinuity")
        if running and span >= 10_000_000_000 and now["refusals"] <= last["refusals"]:
            raise RuntimeError("downstream retries stopped")
        if not running and now["refusals"] != start["refusals"]:
            raise RuntimeError("traffic during offline retention")
        last = now
        samples.append({"active_ns": now["active_ns"] - start["active_ns"],
                        "boottime_ns": now["boottime_ns"] - start["boottime_ns"],
                        "refusals": now["refusals"]})
        print(json.dumps(dict(samples[-1], collector_running=running)), file=sys.stderr, flush=True)
    return {"requested_seconds": seconds, "initial_refusals": start["refusals"], "samples": samples}


def exercise(hold_seconds=0):
    for image in (PYTHON, OTEL):
        docker("image", "inspect", "--format", "{{.Id}}", image)
    tag = "velox-otel-" + secrets.token_hex(8)
    volumes = []
    containers = []
    opts = ["--pull=never", "--platform=linux/amd64", "--read-only", "--cap-drop=ALL",
            "--security-opt=no-new-privileges", "--pids-limit=128", "--memory=256m",
            "--label", f"velox-test={tag}"]

    def volume(role):
        name = docker("volume", "create", "--label", f"velox-test={tag}", f"{tag}-{role}")
        if name != f"{tag}-{role}" or docker("volume", "inspect", "--format",
                '{{ index .Labels "velox-test" }}', name) != tag:
            raise RuntimeError("unexpected test volume")
        volumes.append(name)
        return name

    def mount(name, dest, readonly=False):
        flags = ",readonly" if readonly else ""
        return ["--mount", f"type=volume,src={name},dst=/{dest}{flags}"]

    def start(*args):
        cid = docker("run", "-d", *opts, "--user=10001:10001", *args)
        containers.append(cid)
        return cid

    try:
        keys, storage, queue, copy = (volume(p) for p in ("keys", "backend", "queue", "copy"))
        # Initialize only the new, test-owned volumes.
        docker("run", "--rm", *opts, "--cap-add=CHOWN", "--network=none",
               *mount(keys, "collector"), *mount(storage, "backend"),
               *mount(queue, "queue"), *mount(copy, "restored"),
               PYTHON, "python", "-I", "-c",
               "import os\nfor p in ('/collector/replay','/backend/replay','/queue/replay','/restored/replay'):\n"
               " os.mkdir(p,0o700)\n os.chown(p,10001,10001)")
        files = []
        for name in ("otel_recovery_fixture.py", "retention_store.py", "time_retention_replay.py"):
            files.extend(["--mount", f"type=bind,src={HERE / name},dst=/tests/{name},readonly"])
        host = start("--network=none", *mount(keys, "collector"), *mount(storage, "backend"),
                     *files, PYTHON, *HELPER, "serve")

        def fixture(action):
            return docker("exec", host, *HELPER, action)

        def collector(data):
            return start("--network", f"container:{host}", *mount(keys, "collector", True),
                         *mount(data, "queue"), "--mount",
                         f"type=bind,src={CONFIG},dst=/config.yaml,readonly",
                         OTEL, "--config=/config.yaml")

        def transfer(action, *args):
            return json.loads(docker("run", "--rm", *opts, "--network=none", "--user=10001:10001",
                                     *mount(queue, "queue", True), *mount(copy, "restored"),
                                     *files, PYTHON, *HELPER, action, *args))

        fixture("ready")
        first = collector(queue)
        accepted = json.loads(fixture("submit"))
        if "client didn't provide a certificate" not in docker("logs", first):
            raise RuntimeError("unauthenticated refusal not established")
        print(json.dumps(accepted), file=sys.stderr, flush=True)
        outage = observe_interval(fixture, hold_seconds // 2, running=True)
        docker("kill", "--signal=KILL", first)
        if docker("inspect", "--format", "{{.State.ExitCode}}", first) != "137":
            raise RuntimeError("collector termination was not observed")
        checkpoint = transfer("inspect")
        print(json.dumps({"offline_pin": checkpoint}), file=sys.stderr, flush=True)
        offline = observe_interval(fixture, hold_seconds - hold_seconds // 2, running=False)
        if transfer("restore", checkpoint["sha256"]) != checkpoint:
            raise RuntimeError("queue restore mismatch")
        fixture("release")
        collector(copy)
        restored = json.loads(fixture("verify"))
        if accepted["http_200"] != restored["distinct_retained"] or restored["deduplicated"] < 1:
            raise RuntimeError("incomplete collector recovery")
        return {"release": "HOLD", "scope": "isolated Docker loopback", "collector": OTEL,
                "fixture": PYTHON, "killed_exit": 137, "queue_checkpoint": checkpoint,
                "new_volume_verified": True, "outage": outage, "offline": offline, **accepted, **restored}
    except Exception:
        for cid in containers:
            print(docker("logs", "--tail", "8", cid, check=False), file=sys.stderr)
        raise
    finally:
        for cid in reversed(containers):
            docker("container", "rm", "--force", cid, check=False)
        for name in volumes:
            docker("volume", "rm", name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pull", action="store_true", help="fetch both pinned images before isolation")
    parser.add_argument("--hold-seconds", type=int, default=0,
                        help="split active time between retrying 503 responses and offline storage")
    args = parser.parse_args()
    if not 0 <= args.hold_seconds <= 86400:
        parser.error("hold must be in 0..86400 seconds")
    if args.pull:
        for pinned in (OTEL, PYTHON):
            docker("pull", "--platform=linux/amd64", pinned)
    print(json.dumps(exercise(args.hold_seconds), sort_keys=True))
