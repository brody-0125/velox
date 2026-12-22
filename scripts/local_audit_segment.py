#!/usr/bin/env python3
"""Seal and verify a bounded synthetic audit segment, without deployment authority."""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import stat

LINE_BYTES = 4096
MAX_EVENTS = 1024
MAX_DEPTH = 16
METADATA_BYTES = 1024 * 1024
SCOPE = "velox_synthetic_audit_v1"
EVENTS = ("egress_denied", "wasm_quarantine_observed", "artifact_rejected", "unknown")
OUTCOMES = ("blocked", "observed", "unknown")
METADATA = ("Cargo.lock", "rust-toolchain.toml", "Dockerfile",
            "deploy/systemd/velox-runtime.service")


class Incomplete(ValueError):
    """The input ended before a complete seal."""


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True,
                      allow_nan=False).encode("ascii")


def digest(value):
    return hashlib.sha256(canonical(value)).hexdigest()


def object_pairs(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON key")
        result[key] = value
    return result


def reject_constant(_value):
    raise ValueError("non-finite constant")


def finite_float(value):
    number = float(value)
    if not math.isfinite(number):
        raise ValueError("non-finite number")
    return number


def check_depth(value):
    stack = [(value, 1)]
    while stack:
        item, depth = stack.pop()
        if depth > MAX_DEPTH:
            raise ValueError("JSON nesting exceeds limit")
        if isinstance(item, dict):
            stack.extend((child, depth + 1) for child in item.values())
        elif isinstance(item, list):
            stack.extend((child, depth + 1) for child in item)


def read_row(stream, stored=False):
    row = stream.readline(LINE_BYTES + 1)
    if not row:
        return None
    if len(row) > LINE_BYTES:
        raise ValueError("line exceeds byte limit")
    if not row.endswith(b"\n"):
        if stored:
            raise Incomplete("unterminated final line")
        raise ValueError("input line must end with LF")
    value = json.loads(row.decode("utf-8"), object_pairs_hook=object_pairs,
                       parse_constant=reject_constant, parse_float=finite_float)
    check_depth(value)
    if not isinstance(value, dict):
        raise ValueError("expected an object")
    if stored and canonical(value) + b"\n" != row:
        raise ValueError("invalid stored representation")
    return value


def regular_input(path):
    # Open once and check the resulting descriptor, without waiting on a FIFO.
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise ValueError("expected a regular file")
        return os.fdopen(fd, "rb")
    except BaseException:
        os.close(fd)
        raise


def hex_digest(value):
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) is not None


def snapshot(root):
    files = {}
    for name in METADATA:
        path = root / name
        if path.resolve() != path:
            raise ValueError("symlinked evidence metadata")
        try:
            with regular_input(path) as stream:
                raw = stream.read(METADATA_BYTES + 1)
        except FileNotFoundError:
            files[name] = None
            continue
        if len(raw) > METADATA_BYTES:
            raise ValueError("metadata exceeds byte limit")
        files[name] = hashlib.sha256(raw).hexdigest()
    return files


def header(files):
    return {"kind": "header", "scope": SCOPE, "metadata": files}


def seal_segment(source, output, files):
    first = header(files)
    previous = digest(first)
    rows = [canonical(first) + b"\n"]
    count = 0
    with regular_input(source) as stream:
        while (value := read_row(stream)) is not None:
            if count == MAX_EVENTS:
                raise ValueError("event count exceeds limit")
            event = value.get("event", "unknown")
            outcome = value.get("outcome", "unknown")
            if event not in EVENTS or outcome not in OUTCOMES:
                raise ValueError("invalid event or outcome")
            count += 1
            record = {"kind": "event", "seq": count, "event": event,
                      "outcome": outcome, "previous": previous}
            previous = digest(record)
            rows.append(canonical(record) + b"\n")
    if not count:
        raise ValueError("no events")
    seal = {"kind": "seal", "count": count, "previous": previous}
    head = digest(seal)
    rows.append(canonical({**seal, "head": head}) + b"\n")
    fd = os.open(output, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "wb") as stream:
        stream.writelines(rows)
    return head, count


def verify_segment(path, expected_head):
    with regular_input(path) as stream:
        first = read_row(stream, stored=True)
        if first is None:
            raise Incomplete("missing header and seal")
        files = first.get("metadata")
        if (not isinstance(files, dict) or set(files) != set(METADATA)
                or any(value is not None and not hex_digest(value) for value in files.values())
                or first != header(files)):
            raise ValueError("invalid header")
        previous = digest(first)
        count = 0
        while (row := read_row(stream, stored=True)) is not None:
            if row.get("kind") == "seal":
                seal = {"kind": "seal", "count": count, "previous": previous}
                head = digest(seal)
                if (not count or canonical(row) != canonical({**seal, "head": head})
                        or stream.read(1)):
                    raise ValueError("invalid seal or trailing data")
                if head != expected_head:
                    raise ValueError("external head mismatch")
                return head, count, files
            count += 1
            event = row.get("event")
            outcome = row.get("outcome")
            expected = {"kind": "event", "seq": count, "event": event,
                        "outcome": outcome, "previous": previous}
            if (count > MAX_EVENTS or event not in EVENTS or outcome not in OUTCOMES
                    or canonical(row) != canonical(expected)):
                raise ValueError("invalid event or sequence")
            previous = digest(expected)
        raise Incomplete("missing seal")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    create = commands.add_parser("seal")
    create.add_argument("input", type=Path)
    create.add_argument("output", type=Path)
    check = commands.add_parser("verify")
    check.add_argument("input", type=Path)
    check.add_argument("--expected-head", required=True)
    for command in (create, check):
        command.add_argument("--root", type=Path, default=None)
    args = parser.parse_args()
    report = {"review_status": "HOLD", "ids": "NOT_ASSESSED",
              "deployment_scan": "NOT_RUN"}
    phase = "metadata" if args.command == "seal" else "pin"
    try:
        if args.command == "seal":
            root = args.root.resolve() if args.root else Path(__file__).resolve().parents[1]
            files = snapshot(root)
            phase = "seal"
            head, count = seal_segment(args.input, args.output, files)
            report.update(integrity="sealed", metadata="captured")
        else:
            if not hex_digest(args.expected_head):
                raise ValueError("invalid expected head")
            phase = "verify"
            head, count, files = verify_segment(args.input, args.expected_head)
            report.update(integrity="verified", metadata="not_compared")
            if args.root is not None:
                phase = "metadata"
                actual = snapshot(args.root.resolve())
                if actual != files:
                    report.update(metadata="mismatch")
                elif any(value is None for value in files.values()):
                    report.update(metadata="incomplete")
                else:
                    report.update(metadata="matched")
        report.update(head=head, count=count,
                      missing_metadata=[name for name in METADATA if files[name] is None])
        result = int(report["metadata"] in ("mismatch", "incomplete"))
    except Incomplete:
        report.update(integrity="incomplete", error="missing complete seal")
        result = 1
    except (ValueError, OSError, RuntimeError):
        report.update(integrity=report.get("integrity", "invalid"),
                      error={"metadata": "unsupported metadata input", "seal": "invalid source or output",
                             "pin": "invalid expected head",
                             "verify": "invalid segment or external head mismatch"}[phase])
        result = 2
    print(json.dumps(report, sort_keys=True))
    return result


if __name__ == "__main__":
    raise SystemExit(main())
