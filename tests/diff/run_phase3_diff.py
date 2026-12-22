#!/usr/bin/env python3
"""Compare Rust results with independently declared synthetic golden expectations.

This does not reconstruct an unavailable historical Python implementation or
claim differential equivalence for every input.
"""
import copy
import json
from pathlib import Path
import subprocess
import tempfile

ROOT=Path(__file__).resolve().parents[2]
def vectors():
    cases=[]
    def add(mode,name,doc,ok,needle=None):
        cases.append({"id":name,"mode":mode,"input":doc,"expected_ok":ok,"error_contains":needle})
    signal={"canon_signal":"speed","unit":"m/s","value_type":"float64","valid_range":[0,100],
            "default_ttl_ms":100,"sentinel_policy":"reject_to_invalid","obs_tier_floor":"DECLARED_ONLY","certification_basis":"synthetic"}
    m={"canonical_model_version":"1","transport_mode":"listen_only","signals":[signal]}
    add("canonical","canon-valid",m,True)
    for name,change,needle in [
        ("canon-write",lambda x:x.update(transport_mode="write"),"InvalidTransportMode"),
        ("canon-private",lambda x:x["signals"][0].update(metadata={"CAN_ID":1}),"ForbiddenCandidateKey"),
        ("canon-zero-ttl",lambda x:x["signals"][0].update(default_ttl_ms=0),"InvalidSignalSpec"),
        ("canon-duplicate",lambda x:x["signals"].append(copy.deepcopy(signal)),"DuplicateSignal"),
        ("canon-unversioned-id",lambda x:x["signals"][0].update(signal_id=1),"signal_registry_version")
    ]:
        v=copy.deepcopy(m);change(v);add("canonical",name,v,False,needle)
    event={"transport_mode":"listen_only","privacy":{"scrubbed":True},"time":{"time_trusted":False,"ts_utc":None},"checksum_sha256":"a"*64}
    add("contracts","event-valid",event,True)
    for name,change,needle in [
        ("event-write",lambda x:x.update(transport_mode="write"),"NotListenOnly"),
        ("event-privacy",lambda x:x["privacy"].update(scrubbed=False),"PrivacyNotScrubbed"),
        ("event-utc",lambda x:x["time"].update(ts_utc="2026-01-01"),"UntrustedTimeExposesUtc"),
        ("event-checksum",lambda x:x.update(checksum_sha256="bad"),"InvalidChecksum"),
        ("event-quality",lambda x:x.update(dcas={"signal_quality":"UNKNOWN"}),"InvalidDcasQuality")
    ]:
        v=copy.deepcopy(event);change(v);add("contracts",name,v,False,needle)
    base={"status":"active","utc":100,"counter":14,"previous":10,"exp":180,"repeat":False}
    add("ota","ota-jump",base,True)
    for name,change,ok,needle in [
        ("ota-retiring",{"status":"retiring"},True,None),
        ("ota-revoked",{"status":"revoked"},False,"Revoked"),
        ("ota-unknown-time",{"utc":None},False,"TimeUnknown"),
        ("ota-expired",{"utc":181},False,"Expired"),
        ("ota-equal",{"counter":10},False,"Rollback"),
        ("ota-decreasing",{"counter":9},False,"Rollback"),
        ("ota-replay",{"repeat":True},False,"Replay")
    ]:
        add("ota",name,dict(base,**change),ok,needle)
    return cases

def main():
    cases=vectors()
    with tempfile.TemporaryDirectory() as td:
        path=Path(td)/"cases.json"
        path.write_text(json.dumps(cases))
        proc=subprocess.run(["cargo","run","--locked","--offline","--quiet","-p","velox-runtime","--example","phase3_vectors","--",str(path),str(Path(td)/"ledgers")],
                            cwd=ROOT,check=True,text=True,capture_output=True)
        results=json.loads(proc.stdout)
        assert len(results)==len(cases)
        for expected,actual in zip(cases,results,strict=True):
            assert expected["id"]==actual["id"]
            assert expected["expected_ok"]==actual["ok"],(expected,actual)
            if expected["error_contains"]:
                assert any(expected["error_contains"] in e for e in actual["errors"]),(expected,actual)
        print(json.dumps({"scope":"synthetic_golden_expectations","cases":len(cases),"matched":len(cases),"historical_python_equivalence":False,"results":results},indent=2))
if __name__=="__main__":
    main()
