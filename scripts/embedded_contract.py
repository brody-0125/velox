"""Build bounded, synthetic measurement-replay/1 inputs. No subscription logic."""

import json
import re
from copy import deepcopy

U64 = (1 << 64) - 1
MAX_LINE = 4096
MAX_EVENTS = 4096
MAX_SESSIONS = 32
EPOCHS = ("sim-a", "sim-b")
# A physical channel never chooses its target ID. GNSS stays fixture-only.
CHANNELS = {
    "wheel-reference": {key: -3 for key in (
        "front_left", "front_right", "rear_left", "rear_right"
    )},
    "native-gnss-fixture": {"GroundSpeed": -6},
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def fields(obj, *names):
    require(type(obj) is dict and obj.keys() == set(names), f"expected fields {names}")


def integer(n, low=0, high=U64):
    require(type(n) is int and low <= n <= high, f"expected integer in [{low}, {high}]")


def label(value):
    require(isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9_.-]{1,64}", value),
            "invalid label")


def _unique(pairs):
    result = {}
    for name, value in pairs:
        require(name not in result, f"duplicate key {name}")
        result[name] = value
    return result


def _invalid_number(token):
    raise ValueError(f"expected integer, found {token}")


def parse_line(line):
    require(len(line.encode("utf-8")) <= MAX_LINE, "record too long")
    line = line.removesuffix("\n").removesuffix("\r")
    require("\n" not in line and "\r" not in line, "expected one JSON line")
    try:
        return json.loads(line, object_pairs_hook=_unique, parse_float=_invalid_number,
                          parse_constant=_invalid_number)
    except RecursionError as error:
        raise ValueError("record nested too deeply") from error


def check_sample(sample, profile):
    fields(sample, "contract", "channel", "sequence", "unit", "result")
    require(sample["contract"] == "eit-source/1", "unsupported source version")
    channel = sample["channel"]
    label(channel)
    require(channel in CHANNELS[profile], "channel outside profile")
    integer(sample["sequence"], 1)
    # An identified but wrong unit is a measurement fault for the receiver.
    unit = sample["unit"]
    require(isinstance(unit, str) and 1 <= len(unit.encode("utf-8")) <= 32, "invalid unit")
    result = sample["result"]
    require(isinstance(result, dict), "invalid result")
    kind = result.get("kind")
    if kind in ("disabled", "temporarily_unavailable"):
        fields(result, "kind")
    elif kind == "invalid":
        fields(result, "kind", "reason")
        label(result["reason"])
    else:
        require(kind == "reading", "unknown result")
        fields(result, "kind", "raw", "scale", "accuracy")
        integer(result["raw"], -(1 << 31), (1 << 31) - 1)
        require(result["scale"] == CHANNELS[profile][channel], "wrong channel scale")
        accuracy = result["accuracy"]
        require(isinstance(accuracy, dict), "invalid accuracy")
        if accuracy.get("kind") == "symmetric":
            fields(accuracy, "kind", "bias", "deviation", "scale")
            integer(accuracy["bias"], -128, 127)
            integer(accuracy["deviation"], 0, 255)
            integer(accuracy["scale"], -128, 127)
        else:
            fields(accuracy, "kind")
            require(accuracy["kind"] in ("unknown", "no_measurement_error"), "unknown accuracy")


def check_capture(capture):
    require(isinstance(capture, dict), "invalid capture")
    kind = capture.get("kind")
    if kind == "measured":
        fields(capture, "kind", "epoch", "ns", "uncertainty_ns")
        require(capture["epoch"] in EPOCHS, "unknown capture epoch")
        integer(capture["ns"])
        integer(capture["uncertainty_ns"])
    elif kind == "bounded":
        fields(capture, "kind", "max_delay_ns")
        integer(capture["max_delay_ns"])
    else:
        fields(capture, "kind")
        require(kind == "unknown", "unknown capture kind")


class Schedule:
    """Bind samples before injection. A delivery can only reference an original."""

    def __init__(self, manifest):
        fields(manifest, "contract", "profile", "registry_version", "recovery_samples", "sessions")
        require(manifest["contract"] == "measurement-replay/1", "unsupported replay version")
        require(manifest["registry_version"] == "1.1", "unsupported registry")
        label(manifest["profile"])
        require(manifest["profile"] in CHANNELS, "unknown profile")
        integer(manifest["recovery_samples"], 1, (1 << 32) - 1)
        sessions = manifest["sessions"]
        require(isinstance(sessions, list) and 0 < len(sessions) <= MAX_SESSIONS,
                "invalid session count")
        self._manifest = deepcopy(manifest)
        self._sessions = {}
        last = {}
        for session in self._manifest["sessions"]:
            fields(session, "session_id", "source_id", "generation", "authority")
            sid, source, gen = (session[k] for k in ("session_id", "source_id", "generation"))
            label(sid)
            integer(source, 1)
            integer(gen, 1)
            require(session["authority"] == "fixture", "unconfirmed session")
            require(sid not in self._sessions, "duplicate session")
            require(gen > last.get(source, 0), "generation must increase per source")
            last[source] = gen
            self._sessions[sid] = session
        self._originals = {}
        self._positions = {}
        self._events = []

    def record(self, session_id, line, capture):
        """Register a source line in capture order, returning its immutable key."""
        require(len(self._originals) < MAX_EVENTS, "too many originals")
        label(session_id)
        require(session_id in self._sessions, "unadmitted session")
        session = self._sessions[session_id]
        sample = parse_line(line)
        check_sample(sample, self._manifest["profile"])
        check_capture(capture)
        stream = (session["source_id"], sample["channel"], session["generation"])
        sequence = sample["sequence"]
        require(sequence == self._positions.get(stream, 0) + 1, "gap or repeat before injection")
        key = (*stream, sequence)
        self._originals[key] = (session, sample, deepcopy(capture))
        self._positions[stream] = sequence
        return key

    def _event(self, kind, now_ns, epoch, uncertainty_ns):
        require(len(self._events) < MAX_EVENTS, "too many events")
        integer(now_ns)
        require(epoch in EPOCHS, "unknown gateway epoch")
        if uncertainty_ns is not None:
            integer(uncertainty_ns)
        return dict(contract="eit-event/1", kind=kind, event_index=len(self._events) + 1,
                    now_ns=now_ns, gateway_epoch=epoch, now_uncertainty_ns=uncertainty_ns)

    def deliver(self, key, ingest_ns, now_ns, *, epoch="sim-a", uncertainty_ns=0):
        require(key in self._originals, "unknown original")
        integer(ingest_ns)
        session, sample, capture = self._originals[key]
        event = self._event("deliver", now_ns, epoch, uncertainty_ns)
        event.update(session=session, sample=sample, capture=capture,
                     ingest_ns=ingest_ns, clock_basis="simulation")
        self._events.append(event)
        return deepcopy(event)

    def tick(self, now_ns, *, epoch="sim-a", uncertainty_ns=0):
        self._events.append(self._event("tick", now_ns, epoch, uncertainty_ns))
        return deepcopy(self._events[-1])

    def jsonl(self):
        require(self._events, "empty schedule")
        rows = [json.dumps(row, separators=(",", ":"), allow_nan=False)
                for row in (self._manifest, *self._events)]
        require(len(rows[0]) <= 16384, "encoded manifest too long")
        require(all(len(row) <= MAX_LINE for row in rows[1:]), "encoded record too long")
        require(sum(len(row) + 1 for row in rows) <= 16 * 1024 * 1024, "schedule too large")
        return "\n".join(rows) + "\n"
