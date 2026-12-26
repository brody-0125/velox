#!/usr/bin/env python3
"""Offline Docker test of a real Collector queue with a deliberately unavailable backend."""
import argparse
import json
from pathlib import Path
import secrets
import subprocess
import sys

# Linux amd64. Collector Contrib 0.132.0 and Python 3.13.16 slim-trixie.
OTEL = "otel/opentelemetry-collector-contrib@sha256:e0f565815b2b8e78eb9fdbb80f6190c921ab323aaa8ccceab3255c6d4225f4af"
PYTHON = "python@sha256:70729b46c69b4f1e97c4822c1af3df53a1476cf5ddc6c087c0c10bc3a5678c2f"
HERE = Path(__file__).resolve().parent
CONFIG = HERE.parent / "deploy" / "otel" / "retention-lab.yaml"
HELPER = ["python", "-I", "/tests/otel_recovery_fixture.py"]


def docker(*args, check=True):
    result = subprocess.run(["docker", *args], check=check, stdout=subprocess.PIPE, timeout=120,
                            stderr=subprocess.STDOUT if args[0] == "logs" else None)
    return result.stdout.decode().strip()


def exercise():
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
        return ["--mount", f"type=volume,src={name},dst=/{role}"]

    def start(*args):
        cid = docker("run", "-d", *opts, "--user=10001:10001", *args)
        containers.append(cid)
        return cid

    try:
        queue, storage = volume("collector"), volume("backend")
        # Only these two new, test-owned directories need an initial owner.
        docker("run", "--rm", *opts, "--cap-add=CHOWN", "--network=none", *queue, *storage,
               PYTHON, "python", "-I", "-c",
               "import os\nfor p in ('/collector/lab','/backend/lab'):\n"
               " os.mkdir(p,0o700)\n os.chown(p,10001,10001)")
        files = []
        for name in ("otel_recovery_fixture.py", "lab_retention.py", "time_retention_lab.py"):
            files.extend(["--mount", f"type=bind,src={HERE / name},dst=/tests/{name},readonly"])
        host = start("--network=none", *queue, *storage, *files, PYTHON, *HELPER, "serve")

        def fixture(action):
            return docker("exec", host, *HELPER, action)

        def collector():
            return start("--network", f"container:{host}", *queue, "--mount",
                         f"type=bind,src={CONFIG},dst=/config.yaml,readonly",
                         OTEL, "--config=/config.yaml")

        fixture("ready")
        first = collector()
        accepted = json.loads(fixture("submit"))
        if "client didn't provide a certificate" not in docker("logs", first):
            raise RuntimeError("unauthenticated refusal not established")
        docker("kill", "--signal=KILL", first)
        if docker("inspect", "--format", "{{.State.ExitCode}}", first) != "137":
            raise RuntimeError("collector termination was not observed")
        fixture("release")
        collector()
        restored = json.loads(fixture("verify"))
        if accepted["http_200"] != restored["distinct_retained"] or restored["deduplicated"] < 1:
            raise RuntimeError("incomplete collector recovery")
        return {"release": "HOLD", "scope": "isolated Docker loopback", "collector": OTEL,
                "fixture": PYTHON, "killed_exit": 137, **accepted, **restored}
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
    if parser.parse_args().pull:
        for pinned in (OTEL, PYTHON):
            docker("pull", "--platform=linux/amd64", pinned)
    print(json.dumps(exercise(), sort_keys=True))
