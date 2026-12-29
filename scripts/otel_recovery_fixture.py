"""Inside the isolated Docker test only. Two distinct mTLS trust domains."""
from http.client import HTTPSConnection
from http.server import BaseHTTPRequestHandler, HTTPServer
import json
import os
from pathlib import Path
import shutil
import socket
import ssl
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import retention_store as store
from time_retention_replay import issue, wait_for

ROOT = Path("/backend/replay")
COLLECTOR = Path("/collector/replay")
IN = ROOT / "frontend"
OUT = ROOT / "downstream"
N = 64


def probe(index):
    return store.wire_for(index, 1_800_000_000_000_000_000 + index, index)


def provision():
    issue(IN, {"input": "127.0.0.1", "client": None})
    issue(OUT, {"listener": "127.0.0.1", "output": None})
    for directory, peer in ((IN, "input"), (OUT, "output")):
        for ext in ("key", "pem"):
            shutil.copyfile(directory / f"{peer}.{ext}", COLLECTOR / f"{peer}.{ext}")
        shutil.copyfile(directory / "ca.pem", COLLECTOR / f"{peer}-ca.pem")


def inventory(path):
    """Fingerprint the bounded, offline file_storage directory without TLS material."""
    store.check_path(path, directory=True)
    entries = {}
    total = 0
    for child in sorted(path.iterdir()):
        store.check_path(child)
        total += child.stat().st_size
        store.require(len(entries) < 16 and total <= store.MAX_DB, "oversized queue")
        entries[child.name] = store.digest(child.read_bytes())
    store.require(total > 0, "empty queue")
    return {"files": len(entries), "bytes": total, "sha256": store.digest(store.canonical(entries))}


def recover(source, target, expected):
    original = inventory(source)
    store.require(original["sha256"] == expected, "queue checkpoint mismatch")
    store.check_path(target, directory=True)
    store.require(not any(target.iterdir()), "restore needs an empty volume")
    for path in source.iterdir():
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
        with path.open("rb") as src, os.fdopen(os.open(target / path.name, flags, 0o600), "wb") as dst:
            shutil.copyfileobj(src, dst)
            dst.flush()
            os.fsync(dst.fileno())
    store.sync_dir(target)
    store.require(original == inventory(target), "restored bytes differ")
    return original


def observe():
    store.require(not (ROOT / "online").exists(), "backend already released")
    print(json.dumps({"active_ns": time.monotonic_ns(),
                      "boottime_ns": time.clock_gettime_ns(time.CLOCK_BOOTTIME),
                      "refusals": (ROOT / "outage").stat().st_size}))


def normalize(wire):
    # A standard Collector re-encodes OTLP. The empty proto3 status
    # message may be omitted. No other content change is allowed.
    body = json.loads(wire)
    spans = body["resourceSpans"][0]["scopeSpans"][0]["spans"]
    for span in spans:
        span["status"].setdefault("message", "")
    normalized = store.canonical(body)
    store.require(normalized == probe(int(spans[0]["traceId"][16:], 16)), "unexpected OTLP")
    return normalized


class Backend(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def reply(self, code):
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"{}")

    def do_POST(self):
        size = int(self.headers["Content-Length"])
        store.require(0 < size <= store.MAX_WIRE and self.path == "/v1/traces", "OTLP input")
        peer = store.digest(self.connection.getpeercert(binary_form=True))
        store.require(peer == self.server.pin, "unexpected exporter identity")
        wire = normalize(self.rfile.read(size))
        if not (ROOT / "online").exists():
            with (ROOT / "outage").open("ab") as marker:
                marker.write(b".")
            self.reply(503)
            return
        archive = self.server.archive
        key = store.delivery_id(wire)
        duplicate = key in archive.records
        receipt = archive.retain(key, wire, peer)
        if self.server.first is None:
            # Lose one success after durable storage. The exporter must be
            # allowed to retry without creating a second stored record.
            self.server.first = (key, receipt)
            self.reply(503)
            return
        if duplicate:
            store.require((key, receipt) == self.server.first, "unexpected duplicate")
            self.server.duplicates += 1
        if len(archive.records) == N and self.server.duplicates and not (ROOT / "done").exists():
            pin = archive.snapshot(ROOT / "snapshot")
            result = {"snapshot_sha256": pin, "deduplicated": self.server.duplicates,
                      "chain_sha256": archive.checkpoint[1]}
            (ROOT / "pending").write_bytes(store.canonical(result))
            (ROOT / "pending").rename(ROOT / "done")
        self.reply(200)


def serve():
    provision()
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(OUT / "listener.pem", OUT / "listener.key")
    tls.load_verify_locations(OUT / "ca.pem")
    tls.verify_mode = ssl.CERT_REQUIRED
    with store.open_archive(ROOT / "archive", create=True) as archive:
        with HTTPServer(("127.0.0.1", 14318), Backend) as server:
            server.socket = tls.wrap_socket(server.socket, server_side=True)
            server.pin = store.digest(ssl.PEM_cert_to_DER_cert((OUT / "output.pem").read_text()))
            server.first = None
            server.duplicates = 0
            server.archive = archive
            (ROOT / "ready").touch()
            server.serve_forever()


def submit():
    tls = ssl.create_default_context(cafile=IN / "ca.pem")

    def post(index):
        conn = HTTPSConnection("127.0.0.1", port=4318, context=tls, timeout=5)
        try:
            conn.request("POST", "/v1/traces", body=probe(index), headers={"Content-Type": "application/json"})
            response = conn.getresponse()
            reply = json.loads(response.read(1024))
            store.require(response.status == 200 and reply in ({}, {"partialSuccess": {}}),
                          f"failed admission ({response.status})")
            return "partialSuccess-empty" if reply else "empty-object"
        finally:
            conn.close()

    def listening():
        try:
            with socket.create_connection(("127.0.0.1", 4318), timeout=1):
                return True
        except ConnectionRefusedError:
            return False

    wait_for(listening, "OTLP listener")
    try:
        post(N)
    except ssl.SSLCertVerificationError:
        raise
    except (ssl.SSLError, ConnectionResetError, BrokenPipeError):
        pass
    else:
        raise RuntimeError("missing client identity accepted")
    tls.load_cert_chain(IN / "client.pem", IN / "client.key")
    receipts = [post(i) for i in range(N)]
    wait_for((ROOT / "outage").exists, "actual downstream refusal")
    store.require(not (ROOT / "online").exists(), "backend unexpectedly online")
    print(json.dumps({"http_200": N, "downstream_503": True, "no_client_cert_rejected": True,
                      "collector_responses": {label: receipts.count(label) for label in set(receipts)}}))


def verify():
    wait_for((ROOT / "done").exists, "restored exporter queue", 150)
    report = json.loads((ROOT / "done").read_text())
    (count, head), _, saved = store.verify_snapshot(ROOT / "snapshot", report["snapshot_sha256"])
    store.require(count == N and head == report["chain_sha256"], "wrong inventory")
    for i in range(N):
        wire = probe(i)
        store.require(saved[store.delivery_id(wire)]["wire_sha256"] == store.digest(wire), "changed batch")
    print(json.dumps(dict(report, distinct_retained=N, spans=2 * N)))


if __name__ == "__main__":
    os.umask(0o077)
    store.require({name for _, name in socket.if_nameindex()} == {"lo"}, "missing isolation")
    {"serve": serve, "ready": lambda: wait_for((ROOT / "ready").exists, "fixtures"),
     "observe": observe, "submit": submit, "release": lambda: (ROOT / "online").touch(),
     "inspect": lambda: print(json.dumps(inventory(Path("/queue/replay")))),
     "restore": lambda: print(json.dumps(recover(Path("/queue/replay"), Path("/restored/replay"), sys.argv[2]))),
     "verify": verify}[sys.argv[1]]()
