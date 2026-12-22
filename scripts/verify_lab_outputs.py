#!/usr/bin/env python3
"""Check observed offline run artifacts without asserting real-time or HIL guarantees."""
import argparse
import json
from pathlib import Path

def lines(path):
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]

def verify(root):
    count=json.loads((root/"collector.json").read_text())["published"]
    diagnostics=lines(root/"diag.jsonl")
    spool=lines(root/"spool.jsonl")
    sentinel=lines(root/"sentinel.jsonl")
    vss=lines(root/"vss.jsonl")
    metrics=json.loads((root/"metrics.json").read_text())
    if not all(len(x)==count for x in (diagnostics,spool,sentinel,vss)):
        raise ValueError("observer output counts differ")
    order=[x["frame_seq"] for x in diagnostics]
    if not all([x["frame_seq"] for x in rows]==order for rows in (spool,sentinel,vss)):
        raise ValueError("observer source order differs")
    if metrics["processed"]!=count or metrics["histogram"]["count"]!=count or metrics["remote_exported"]:
        raise ValueError("metrics discrepancy")
    for x in sentinel:
        if x["quality"]!="OK" and (x["value"] is not None or x["score"] is not None):
            raise ValueError("stale or invalid sample exposed as valid")
    for x in vss:
        if x["quality"]!="OK" and x["value"] is not None:
            raise ValueError("stale or invalid VSS value")
        if "timestamp_utc" in x:
            raise ValueError("unexpected synthesized wall clock")
    return {"scope":"local_offline_replay","published":count,"independent_observers":5,"verified":True}

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("directory",type=Path)
    print(json.dumps(verify(p.parse_args().directory),indent=2))
