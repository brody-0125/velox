#!/usr/bin/env python3
"""Check observed offline run artifacts without asserting real-time or HIL guarantees."""
import argparse
import json
from pathlib import Path

def lines(path):
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]

def verify(root, *, example=False):
    collector=json.loads((root/"collector.json").read_text())
    count=collector["published"]
    if (type(count) is not int or not 1 <= count <= 1 << 18
            or collector.get("ipc") != "sealed_memfd_v1" or collector.get("time_trusted") is not False
            or collector.get("mode") != "offline_replay" or collector.get("transport_mode") != "listen_only"):
        raise ValueError("invalid offline replay boundary")
    diagnostics=lines(root/"diag.jsonl")
    spool=lines(root/"spool.jsonl")
    sentinel=lines(root/"sentinel.jsonl")
    vss=lines(root/"vss.jsonl")
    metrics=json.loads((root/"metrics.json").read_text())
    if not all(len(x)==count for x in (diagnostics,spool,sentinel,vss)):
        raise ValueError("observer output counts differ")
    order=[x["frame_seq"] for x in diagnostics]
    if order != list(range(1,count+1)):
        raise ValueError("missing or repeated input frame")
    if not all([x["frame_seq"] for x in rows]==order for rows in (spool,sentinel,vss)):
        raise ValueError("observer source order differs")
    if metrics["processed"]!=count or metrics["histogram"]["count"]!=count or metrics["remote_exported"]:
        raise ValueError("metrics discrepancy")
    if example:
        # The first two samples may expire before inspection. The last two
        # have fixed outcomes regardless of how quickly the observers start.
        if count != 4 or [x["quality"] for x in sentinel[2:]] != ["INVALID", "STALE"]:
            raise ValueError("unexpected example replay count or signal quality")
    for x in sentinel:
        if x["quality"]!="OK" and (x["value"] is not None or x["score"] is not None):
            raise ValueError("stale or invalid sample exposed as valid")
    for x in vss:
        if x["quality"]!="OK" and x["value"] is not None:
            raise ValueError("stale or invalid VSS value")
        if "timestamp_utc" in x:
            raise ValueError("unexpected synthesized wall clock")
    return {"scope":"local_offline_replay","published":count,"ipc":collector["ipc"],"independent_observers":5,"verified":True}

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("directory",type=Path)
    p.add_argument("--example", action="store_true", help="check the bundled four-frame example")
    args = p.parse_args()
    print(json.dumps(verify(args.directory, example=args.example), indent=2))
