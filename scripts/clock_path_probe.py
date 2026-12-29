"""One-way delay on a private bridge, outside both NTS endpoint queues."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import select
import socket
import statistics
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import clock_delay_probe
import retention_store as store
import time_retention_replay as replay


def link(role, address):
    # ip netns binds only inside the wrapper's private /run and mount namespace.
    name = "velox-" + role
    port = "to-" + role
    replay.run("ip", "netns", "add", name)
    replay.run("ip", "link", "add", port, "type", "veth", "peer", "name", "eth0", "netns", name)
    replay.run("ip", "link", "set", port, "master", "fixture", "up")
    replay.run("ip", "-n", name, "link", "set", "lo", "up")
    replay.run("ip", "-n", name, "link", "set", "eth0", "up")
    replay.run("ip", "-n", name, "address", "add", address, "dev", "eth0")
    store.require(not replay.run("ip", "-n", name, "route", "show", "default"), "unexpected uplink")
    return ["ip", "netns", "exec", name, "setpriv", "--bounding-set=-sys_time,-sys_admin,-net_admin",
            sys.executable, "-I", str(Path(__file__).resolve()), role]


def verify_delay(stats, rows, delay, direction):
    """Check actual forwarding times and the clock's independent observations."""
    store.require(stats["direction"] == direction and stats["requests"] > 0
                  and stats["requests"] == stats["replies"] == len(stats["holds_ns"])
                  and min(stats["holds_ns"]) >= delay * 1_000_000, "incomplete or short delay")
    recent = [row for row in rows if row and row["nts_authenticated"] and row["last_polls_received"]]
    store.require(recent, "no recent authenticated poll")
    observed = statistics.median(row["root_delay_ns"] for row in recent)
    store.require(observed >= delay * 900_000,
                  f"median root delay {observed} ns below 90% of {delay} ms")
    return dict(delayed_packets=stats["requests"], minimum_hold_ns=min(stats["holds_ns"]),
                median_root_delay_ns=observed)


def forward_time_packets(delay, direction):
    """Only relay opaque NTS datagrams between the two fixed private endpoints."""
    store.require(delay in (5, 75) and direction in ("request", "reply"), "unexpected relay mode")
    stats = dict(requests=0, replies=0, direction=direction, holds_ns=[])

    def hold():
        start = time.monotonic_ns()
        time.sleep(delay / 1000)
        stats["holds_ns"].append(time.monotonic_ns() - start)

    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as front, \
            socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as back:
        front.bind(("192.0.2.4", 123))
        back.connect(("192.0.2.1", 123))
        back.settimeout(1)
        Path("/run/velox-time/relay-ready").touch()
        while True:
            ready, _, _ = select.select([sys.stdin, front], [], [])
            if sys.stdin in ready:
                (replay.NTS / "relay.json").write_bytes(store.canonical(stats))
                return
            request, peer = front.recvfrom(65535)
            store.require(peer[0] == "192.0.2.2", "unexpected clock client")
            stats["requests"] += 1
            if direction == "request":
                hold()
            back.send(request)
            reply = back.recv(65535)
            if direction == "reply":
                hold()
            front.sendto(reply, peer)
            stats["replies"] += 1


@contextmanager
def service(command, ready):
    with subprocess.Popen(command, stdin=subprocess.PIPE) as proc:
        try:
            replay.wait_for(lambda: proc.poll() is None and ready(), "private clock service")
            yield proc
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=15)
            finally:
                replay.stop_daemon(proc)
    store.require(proc.returncode == 0, "private clock service shutdown")


def experiment(binary, out, delay, direction):
    replay.setup()
    store.require(delay in (5, 75) and direction in ("request", "reply"), "unexpected delay")
    replay.run("ip", "link", "add", "fixture", "type", "bridge")
    replay.run("ip", "link", "set", "fixture", "up")
    server = link("server", "192.0.2.1/24")
    client = link("client", "192.0.2.2/24")
    relay = link("relay", "192.0.2.4/24")
    replay.run("ip", "-n", "velox-client", "address", "add", "192.0.2.3/32", "dev", "lo")
    relay.extend([str(delay), direction])
    with service(server, Path("/run/upstream/chronyd.sock").is_socket) as clock, \
            service(relay, Path("/run/velox-time/relay-ready").exists) as hop:
        result = json.loads(replay.run(*client, binary, out, str(delay), timeout=240))
        store.require(clock.poll() is None and hop.poll() is None, "time path stopped")
    stats = json.loads((replay.NTS / "relay.json").read_bytes())
    rows = [json.loads(line)["evidence"] for line in (out / "samples.jsonl").read_bytes().splitlines()]
    result.update(scope="isolated UDP relay", direction=direction, **verify_delay(stats, rows, delay, direction))
    (out / "report.json").write_bytes(store.canonical(result) + b"\n")
    print(json.dumps(result))


if __name__ == "__main__":
    args = sys.argv[1:]
    if os.getpid() == 1 and len(args) == 4:
        experiment(args[0], Path(args[1]).absolute(), int(args[2]), args[3])
    else:
        store.require(os.path.ismount("/run/velox-full") and not replay.run("ip", "route", "show", "default"),
                      "use the namespace wrapper")
        if args == ["server"]:
            with replay.upstream(relay=True):
                sys.stdin.buffer.read(1)
        elif len(args) == 3 and args[0] == "relay":
            forward_time_packets(int(args[1]), args[2])
        else:
            role, binary, saved, delay = args
            store.require(role == "client" and delay in ("5", "75"), "unexpected observation")
            replay.BIN, replay.OUT = Path(binary).absolute(), Path(saved).absolute()
            replay.ROOT = replay.OUT / "archive"
            print(json.dumps(clock_delay_probe.observe(int(delay))))
