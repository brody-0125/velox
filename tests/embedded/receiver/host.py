"""Bounded, line-oriented process control for the Linux integration tests."""
import json
import os
from pathlib import Path
import select
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
REGISTRY = HERE.parents[2] / "canonical_model" / "signals.yaml"


def check(ok, detail):
    if not ok:
        raise ValueError(detail)


class Process:
    def __init__(self, command, marker):
        self.marker = marker
        self.buffer = b""
        self.child = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      env={**os.environ, "EIT_REGISTRY": str(REGISTRY)})

    def send(self, line):
        check("\n" not in line and "\r" not in line, "expected one line")
        self.child.stdin.write(line.encode() + b"\n")
        self.child.stdin.flush()

    def receive(self):
        deadline = time.monotonic() + 10
        while True:
            check(len(self.buffer) <= 65536, "oversized output")
            if b"\n" in self.buffer:
                line, self.buffer = self.buffer.split(b"\n", 1)
                if line.startswith(self.marker):
                    return line[len(self.marker):].decode()
                continue
            left = deadline - time.monotonic()
            check(left > 0 and select.select([self.child.stdout], [], [], left)[0],
                  f"timeout from {self.child.pid}")
            data = os.read(self.child.stdout.fileno(), 4096)
            check(data, f"premature EOF from {self.child.pid}")
            self.buffer += data

    def finish(self, command, count):
        self.send(command)
        check(self.receive() == f"END {count}", "bad end marker")
        tail, _ = self.child.communicate(timeout=10)
        check(self.child.returncode == 0, "child failed after end marker")
        check(self.marker not in self.buffer + tail, "extra output after end marker")

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        if self.child.poll() is None:
            self.child.kill()
            self.child.wait(timeout=10)
        self.child.stdin.close()
        self.child.stdout.close()


class Receiver(Process):
    def __init__(self, executable):
        super().__init__([executable, "--ignored", "--exact",
                          "measurement::replay::embedded_pipe::serve",
                          "--nocapture", "--test-threads=1"], b"EIT2 ")

    def begin(self, header):
        self.send(json.dumps(header))
        check(self.receive() == "READY", "receiver handshake")
        self.count = 0

    def step(self, event):
        self.send(json.dumps(event, separators=(",", ":")))
        row = json.loads(self.receive())
        check(row["event_index"] == event["event_index"] and row["now_ns"] == event["now_ns"]
              and row["time_trusted"] is False, "inconsistent decision")
        self.count += 1
        return row

    def done(self):
        self.finish("finish", self.count)


def verify(binary, name, channel, values):
    header, *events = map(json.loads, (HERE.parent / f"{name}.jsonl").read_text().splitlines())
    with Receiver(binary) as receiver:
        receiver.begin(header)
        rows = [receiver.step(e) for e in events]
        receiver.done()
    views = [r["views"]["7/" + channel] for r in rows]
    check([v["value"] for v in views] == values, views)
    if name == "restart":
        check(rows[4]["input"]["reason"] == "old_generation", rows[4])
        check(views[4]["recovery"] == [1, 3], views[4])
        check(rows[-1]["input"]["reason"] == "duplicate" and views[-1]["reason"] == "expired",
              rows[-1])
    else:
        check(views[2]["accuracy"]["deviation"] == 0.3, views[2])
        check(views[3]["reason"] == "temporarily_unavailable", views[3])
        check(views[5]["recovery"] == [2, 3], views[5])
    print(f"{name}: {len(rows)} incremental decisions match finite replay and expected values")


if __name__ == "__main__":
    verify(sys.argv[1], "restart", "front_left", [None, None, 12.5, None, None, None, 8, 8, None])
    verify(sys.argv[1], "withdrawal", "GroundSpeed", [None, None, 12.5, None, None, None, 12.5])
