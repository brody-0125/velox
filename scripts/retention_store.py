"""Bounded, append-only storage for the synthetic commit-v1 loopback test.

The receiver accepts only the fixed probe emitted by retention_probe.rs.
No endpoint discovery, wall-clock expiry, automatic replay or deployment gate.
"""
import fcntl
import hashlib
import json
import os
import re
import sqlite3
import stat
from contextlib import closing, contextmanager
from pathlib import Path

ENDPOINT = "https://192.0.2.3:4318/v1/traces"
MAX_WIRE = 64 * 1024
MAX_ROWS = 16384
MAX_BYTES = 32 * 1024 * 1024
MAX_DB = 64 * 1024 * 1024
DATABASE = "retained.sqlite3"
SCHEMA = """CREATE TABLE retained (
    seq INTEGER PRIMARY KEY, ident TEXT NOT NULL UNIQUE, wire BLOB NOT NULL,
    client TEXT NOT NULL, head TEXT NOT NULL
) STRICT"""
# The v1 chain and counter name are part of archived receipts. Keep their bytes stable.
GENESIS = hashlib.sha256(b"velox/lab/retained/v1").hexdigest()
DIGEST = re.compile("[0-9a-f]{64}")


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def canonical(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("ascii")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def wire_for(sequence, utc_ns, boot_ns):
    """Single synthetic trace, two ordered spans. No free-form data."""
    require(0 <= sequence < 2**64 and 1_767_225_600_000_000_000 <= utc_ns < 2**64
            and 0 <= boot_ns < 2**63, "invalid probe numbers")
    spans = [{
        "traceId": f"{1:016x}{sequence:016x}", "spanId": f"{number:016x}",
        "name": "retention_probe", "kind": 1,
        "startTimeUnixNano": str(utc_ns), "endTimeUnixNano": str(utc_ns),
        "status": {"code": 1, "message": ""},
        "attributes": [
            {"key": "velox.signal.canon", "value": {"stringValue": "lab_counter"}},
            {"key": "velox.time.trusted", "value": {"boolValue": True}},
            {"key": "velox.boot_time_ns", "value": {"intValue": str(boot_ns)}},
        ],
    } for number in (1, 2)]
    return canonical({"resourceSpans": [{
        "resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "velox-platform"}}]},
        "scopeSpans": [{"scope": {"name": "velox-metrics-exporter"}, "spans": spans}],
    }]})


def delivery_id(wire):
    """Rebuild the exact sender envelope and ordered-events digest independently."""
    require(isinstance(wire, bytes) and 0 < len(wire) <= MAX_WIRE, "invalid wire size")
    try:
        spans = json.loads(wire.decode("ascii"))["resourceSpans"][0]["scopeSpans"][0]["spans"]
        first = spans[0]
        expected = wire_for(int(first["traceId"][16:], 16), int(first["startTimeUnixNano"]),
                            int(first["attributes"][2]["value"]["intValue"]))
    except (KeyError, IndexError, TypeError, ValueError, RecursionError):
        raise ValueError("invalid probe") from None
    # Exact bytes also reject duplicate keys, unexpected fields and reordered spans.
    require(expected == wire, "noncanonical probe")
    h = hashlib.sha256(b"velox/http/ordered-events/v1\0")
    for span in spans:
        event = {"transport_mode": "listen_only", "privacy": {"scrubbed": True},
                 "time": {"time_trusted": True, "ts_utc": None}, "span": span}
        event["checksum_sha256"] = digest(canonical(event))
        h.update(canonical({"key": "telemetry/lab_counter", "event": event}) + b"\n")
    return h.hexdigest()


def binding_for(seq, ident, wire):
    return {"version": 1, "sequence": seq, "deliveryId": ident, "count": 2,
            "endpointSha256": digest(ENDPOINT.encode()), "wireSha256": digest(wire)}


def commit(previous, seq, ident, wire, client):
    require(isinstance(client, str) and DIGEST.fullmatch(client), "invalid client pin")
    require(delivery_id(wire) == ident, "wrong delivery id")
    binding = binding_for(seq, ident, wire)
    head = digest(canonical([previous, client, binding]))
    return head, canonical({"veloxCommit": dict(binding, chainSha256=head)})


def journal_binding(wire, receipt):
    return {"count": 2, "wire_sha256": digest(wire), "endpoint_sha256": digest(ENDPOINT.encode()),
            "response_sha256": digest(receipt)}


def check_path(path, directory=False):
    meta = path.lstat()
    require(meta.st_uid == os.geteuid() and stat.S_IMODE(meta.st_mode) == (0o700 if directory else 0o600)
            and (stat.S_ISDIR(meta.st_mode) if directory else
                 stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1 and meta.st_size <= MAX_DB),
            "unsafe storage path")


def sync_dir(root):
    fd = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def empty_file(path):
    os.close(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600))


def scan(db, checkpoint=None, *, include_probes=False):
    """Validate every committed row and, if supplied, an earlier external prefix."""
    require(db.execute("PRAGMA integrity_check(1)").fetchall() == [("ok",)], "damaged database")
    schema = db.execute("SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL").fetchall()
    require(schema == [(SCHEMA,)], "unknown schema")
    head, size, records = GENESIS, 0, {}
    matched = checkpoint is None
    for seq, ident, wire, client, saved in db.execute("SELECT * FROM retained ORDER BY seq"):
        size += len(wire)
        require(seq == len(records) + 1 and seq <= MAX_ROWS and size <= MAX_BYTES
                and ident not in records, "invalid inventory")
        head, receipt = commit(head, seq, ident, wire, client)
        require(head == saved, "broken chain")
        if checkpoint == (seq, head):
            matched = True
        records[ident] = journal_binding(wire, receipt)
        if include_probes:
            # commit() has already checked the exact canonical two-span body.
            spans = json.loads(wire)["resourceSpans"][0]["scopeSpans"][0]["spans"]
            records[ident]["probe"] = int(spans[0]["traceId"][16:], 16)
    require(matched, "checkpoint missing or changed")
    return (len(records), head), size, records


class Archive:
    def __init__(self, db, checkpoint):
        self.db = db
        self.checkpoint, self.size, self.records = scan(db, checkpoint)

    def retain(self, ident, wire, client):
        """Return receipt bytes only after SQLite reports a successful commit."""
        require(isinstance(ident, str) and DIGEST.fullmatch(ident)
                and isinstance(wire, bytes) and 0 < len(wire) <= MAX_WIRE, "invalid delivery")
        with self.db:
            self.db.execute("BEGIN IMMEDIATE")
            previous = self.db.execute(
                "SELECT seq, wire, client, head FROM retained WHERE ident=?", (ident,)).fetchone()
            if previous:
                seq, saved, peer, head = previous
                require((wire, client) == (saved, peer), "delivery conflict")
                receipt = canonical({"veloxCommit": dict(binding_for(seq, ident, wire), chainSha256=head)})
                require(self.records.get(ident) == journal_binding(wire, receipt), "changed receipt")
                return receipt
            count, root = self.checkpoint
            if count >= MAX_ROWS or self.size + len(wire) > MAX_BYTES:
                raise OverflowError("archive full")
            head, receipt = commit(root, count + 1, ident, wire, client)
            self.db.execute("INSERT INTO retained VALUES (?,?,?,?,?)",
                            (count + 1, ident, wire, client, head))
        self.checkpoint = (count + 1, head)
        self.size += len(wire)
        self.records[ident] = journal_binding(wire, receipt)
        return receipt

    def snapshot(self, dest):
        """Consistent backup in a new private directory. Publish the pin last."""
        require(self.records, "empty snapshot")
        dest.mkdir(mode=0o700)
        path = dest / DATABASE
        empty_file(path)
        with closing(sqlite3.connect(path)) as other:
            self.db.backup(other)
            require(scan(other, self.checkpoint) == (self.checkpoint, self.size, self.records),
                    "backup mismatch")
        with path.open("rb") as saved:
            os.fsync(saved.fileno())
        sync_dir(dest)
        sync_dir(dest.parent)
        return file_digest(path)


def file_digest(path):
    check_path(path)
    h = hashlib.sha256()
    with path.open("rb") as data:
        for chunk in iter(lambda: data.read(65536), b""):
            h.update(chunk)
    return h.hexdigest()


@contextmanager
def open_archive(root, *, create=False, checkpoint=None):
    """One cooperative writer in a private Linux directory. Never auto-reinitialize."""
    root = Path(root)
    if create:
        root.mkdir(mode=0o700)
        sync_dir(root.parent)
    check_path(root, directory=True)
    path = root / DATABASE
    lock = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        if create:
            empty_file(path)
        check_path(path)
        for entry in root.iterdir():
            require(entry.name in (DATABASE, DATABASE + "-journal"), "unexpected storage entry")
            check_path(entry)
        with closing(sqlite3.connect(path.absolute().as_uri() + "?mode=rw", uri=True,
                                     isolation_level=None, timeout=2)) as db:
            db.execute("PRAGMA trusted_schema=OFF")
            require(db.execute("PRAGMA journal_mode=DELETE").fetchone() == ("delete",), "journal mode")
            db.execute("PRAGMA synchronous=EXTRA")
            require(db.execute("PRAGMA synchronous").fetchone() == (3,), "sync mode")
            pages = MAX_DB // db.execute("PRAGMA page_size").fetchone()[0]
            require(db.execute(f"PRAGMA max_page_count={pages}").fetchone() == (pages,), "storage limit")
            if create:
                db.execute(SCHEMA)
                sync_dir(root)
            yield Archive(db, checkpoint)
    finally:
        os.close(lock)


def verify_snapshot(root, pin, *, include_probes=False):
    """Open a closed backup read-only, using an independently retained SHA-256."""
    root = Path(root)
    check_path(root, directory=True)
    path = root / DATABASE
    require(list(root.iterdir()) == [path] and file_digest(path) == pin, "unexpected snapshot")
    with closing(sqlite3.connect(path.absolute().as_uri() + "?mode=ro&immutable=1", uri=True)) as db:
        db.execute("PRAGMA trusted_schema=OFF")
        result = scan(db, include_probes=include_probes)
        require(result[2], "empty snapshot")
        return result


def restore_snapshot(root, pin, dest):
    """Validate before and after copying. Never replace a previous store."""
    expected = verify_snapshot(root, pin)
    dest.mkdir(mode=0o700)
    path = dest / DATABASE
    empty_file(path)
    with (root / DATABASE).open("rb") as source, path.open("r+b") as target:
        for block in iter(lambda: source.read(65536), b""):
            target.write(block)
        target.flush()
        os.fsync(target.fileno())
    sync_dir(dest)
    sync_dir(dest.parent)
    require(verify_snapshot(dest, pin) == expected, "restored snapshot mismatch")
    return expected[0]


def reconcile(records, report):
    """Compare the stopped sender's complete reconcile_http inventory, without replay."""
    expected_classes = {f"{name}.ndjson" for name in (
        "security_audit", "critical_dcas_sotif", "ota_transition", "medium_window",
        "short_raw", "audit_long")}
    require(set(report) == {"automatic_replay", "classes"} and report["automatic_replay"] is False
            and isinstance(report["classes"], list) and len(report["classes"]) == len(expected_classes),
            "incomplete journal")
    seen = set()
    accepted = unresolved = missing = expired = 0
    for group in report["classes"]:
        name = group["class"]
        require(set(group) == {"class", "attempts", "uncommitted_files", "uncommitted_bytes"}
                and name in expected_classes and isinstance(group["attempts"], list)
                and len(group["attempts"]) <= 4096
                and all(type(group[k]) is int and group[k] == 0
                        for k in ("uncommitted_files", "uncommitted_bytes")),
                "unexpected journal class or temporary write")
        expected_classes.remove(name)
        for item in group["attempts"]:
            ident = item["delivery_id"]
            require(set(item) == {"delivery_id", "count", "state", "wire_sha256", "endpoint_sha256",
                                  "response_sha256", "primary_file"}
                    and name == "medium_window.ndjson" and DIGEST.fullmatch(ident)
                    and ident not in seen and item["primary_file"] == f".http-v1-{name}-{ident}"
                    and item["endpoint_sha256"] == digest(ENDPOINT.encode())
                    and DIGEST.fullmatch(item["wire_sha256"])
                    and type(item["count"]) is int and item["count"] == 2,
                    "wrong sender binding")
            seen.add(ident)
            saved = records.get(ident)
            if saved is not None:
                require(all(item[k] == saved[k] for k in ("count", "wire_sha256", "endpoint_sha256")),
                        "stored batch mismatch")
            if item["state"] == "http-accepted":
                require(saved is not None and item["response_sha256"] == saved["response_sha256"],
                        "missing batch or wrong receipt")
                accepted += 1
            elif item["state"] == "clock-expired":
                require(saved is None and item["response_sha256"] is None, "unexpected expired delivery")
                expired += 1
            else:
                require(item["state"] == "delivery-unknown" and item["response_sha256"] is None,
                        "unexpected sender state")
                if saved is None:
                    missing += 1
                else:
                    unresolved += 1
    require(records and records.keys() <= seen, "empty archive or orphaned batch")
    return {"accepted_matched": accepted, "clock_expired": expired,
            "unknown_stored": unresolved, "unknown_absent": missing,
            "automatic_replay": False, "release": "HOLD"}


def journal_bytes(path):
    """Accept a bounded, closed reconciliation file. Never wait for a stream."""
    limit = 8 * 1024 * 1024
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as source:
        before = os.fstat(source.fileno())
        require(stat.S_ISREG(before.st_mode) and before.st_nlink == 1
                and 0 < before.st_size <= limit, "invalid journal file")
        data = source.read(limit + 1)
        after = os.fstat(source.fileno())
        require(before.st_size == len(data) == after.st_size and before.st_mtime_ns == after.st_mtime_ns,
                "journal changed during verification")
    return data


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser(description="Verify a closed synthetic backup and sender inventory")
    parser.add_argument("backup", type=Path)
    parser.add_argument("--sha256", required=True)
    parser.add_argument("--journal", type=Path, required=True)
    args = parser.parse_args()

    def unique(pairs):
        require(len(dict(pairs)) == len(pairs), "duplicate journal key")
        return dict(pairs)

    try:
        _, _, inventory = verify_snapshot(args.backup, args.sha256)
        result = reconcile(inventory, json.loads(journal_bytes(args.journal), object_pairs_hook=unique))
    except (KeyError, TypeError, ValueError, OSError, RecursionError, sqlite3.Error):
        parser.exit(1, "Snapshot or journal verification failed\n")
    print(json.dumps(result, sort_keys=True))
    if result["unknown_absent"] or result["unknown_stored"]:
        raise SystemExit(2)
