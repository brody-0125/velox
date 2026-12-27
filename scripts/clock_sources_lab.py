"""Pause one of two local time daemons inside the private time lab."""
import json
from pathlib import Path
import shutil
import signal
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import lab_retention as store
import time_retention_lab as lab

PRIMARY = "192.0.2.1"
PARTNER = "192.0.2.4"


def setup_peer():
    lab.setup()
    second = lab.NTS / "peer"
    lab.issue(second, {"partner": PARTNER})
    second.chmod(0o750)
    shutil.chown(second, group="_chrony")
    for name in ("ca.pem", "partner.pem", "partner.key"):
        shutil.chown(second / name, group="_chrony")
        (second / name).chmod(0o640)
    store.require((second / "ca.pem").read_bytes() != (lab.NTS / "ca.pem").read_bytes(), "shared CA")
    peer = lab.RUN / "partner"
    peer.mkdir(mode=0o700)
    shutil.chown(peer, user="_chrony", group="_chrony")
    lab.OUT.mkdir(mode=0o700)
    with store.open_archive(lab.ROOT, create=True):
        pass


def reference(main):
    name, ip, key = ("upstream", PRIMARY, "clock") if main else ("partner", PARTNER, "peer/partner")
    return lab.daemon(name, f"""bindaddress {ip}
local stratum 2
allow 192.0.2.0/24
ntsservercert {lab.NTS}/{key}.pem
ntsserverkey {lab.NTS}/{key}.key
""")


def paired_client():
    return lab.daemon("chrony", f"""server {PRIMARY} nts certset 1 iburst minpoll 0 maxpoll 0
server {PARTNER} nts certset 2 iburst minpoll 0 maxpoll 0
bindacqaddress 192.0.2.2
port 0
nosystemcert
ntstrustedcerts 1 {lab.NTS}/ca.pem
ntstrustedcerts 2 {lab.NTS}/peer/ca.pem
minsources 2
combinelimit 100
""")


def sources():
    rows = lab.run("chronyc", "-n", "-c", "sources").decode().splitlines()
    parsed = [r.split(",") for r in rows]
    store.require(len(parsed) == 2 and all(len(a) == 10 and a[0] == "^" for a in parsed), "two NTP sources")
    result = {a[2]: (a[1], int(a[5], 8)) for a in parsed}
    store.require(set(result) == {PRIMARY, PARTNER}, "wrong sources")
    return result


def paired():
    reading = lab.clock()
    if reading["time_trusted"] and reading["evidence"]["sources"] == 2:
        state = sources()
        if {s[0] for s in state.values()} == {"*", "+"} and all(r & 1 for _, r in state.values()):
            return reading, state


def observed_miss(a, b, target, role):
    # Only compare intervals where the same two roles bracket the read
    # and the other peer still reports a reply to its latest poll.
    other = PARTNER if target == PRIMARY else PRIMARY
    return (a[target] == b[target] and a[target][0] == role and not a[target][1] & 1
            and a[other][0] == b[other][0] == ("+" if role == "*" else "*")
            and bool(a[other][1] & b[other][1] & 1))


def pause(daemons, role, seq):
    before, pair = lab.wait_for(paired, "both NTS servers combined", 45)
    target = next(ip for ip in pair if pair[ip][0] == role)
    other = next(ip for ip in pair if ip != target)
    proc = daemons[target]
    rows = []
    withheld = None
    start = time.monotonic_ns()
    try:
        proc.send_signal(signal.SIGSTOP)
        for n in range(1, 13):
            time.sleep(max(0, n - (time.monotonic_ns() - start) / 1e9))
            a = sources()
            read = lab.clock()
            b = sources()
            missing = observed_miss(a, b, target, role)
            if missing:
                store.require(not read["time_trusted"], "accepted after observed missing reply")
                if withheld is None:
                    withheld = lab.send(seq, recheck=True, paired=True)
                    store.require(withheld["result"] == "local-only", "request during visible source loss")
            rows.append(dict(second=n, elapsed_ns=time.monotonic_ns() - start,
                             target_before=a[target], target_after=b[target],
                             other_before=a[other], other_after=b[other],
                             stable_miss=missing, report=read))
        store.require(withheld is not None, "no stable lost poll with second server responding")
    finally:
        proc.send_signal(signal.SIGCONT)
    recovered, _ = lab.wait_for(paired, "both NTS sources recovered", 60)
    sent = lab.attempt(seq+1, "accepted", recheck=True, paired=True)
    store.require(sent["evidence"]["sources"] == 2, "recovery without both sources")
    return dict(paused_role=role, before=before, samples=rows, held=withheld, recovered=recovered, sent=sent)


def check_floor():
    # The ordinary adapter can authorize one healthy peer. The paired probe
    # must withhold its own observation when only that peer contributes.
    lab.wait_for(lab.selected, "one authenticated server", 45)
    for seq in range(41, 51):
        sample = lab.send(seq, recheck=True, paired=True)
        store.require(sample["result"] == "local-only", "sent below contributor floor")
        data = sample["evidence"]
        if (data and data["sources"] == 1 and data["nts_authenticated"]
                and data["last_polls_received"] and data["estimated_error_ns"] <= 50_000_000):
            return sample
        time.sleep(.15)
    raise RuntimeError("no single-source observation within budget")


def exercise():
    setup_peer()
    with reference(True) as first, reference(False) as second, lab.receiver(lab.ROOT):
        with lab.client():
            single = check_floor()
        with paired_client():
            lab.wait_for(paired, "two authenticated sources", 45)
            initial = lab.attempt(20, "accepted", recheck=True, paired=True)
            store.require(initial["evidence"]["sources"] == 2, "initial probe lacked both sources")
            daemons = {PRIMARY: first, PARTNER: second}
            trials = [pause(daemons, role, n) for n, role in enumerate(["+", "*"], 21)]
    report, _ = lab.checkpoint(lab.ROOT, "final", None)
    store.require(report["accepted_matched"] == report["committed"] == 3
                  and report["unknown_stored"] == report["unknown_absent"] == 0,
                  "unresolved two-source experiment")
    return {"release": "HOLD", "single_source": single, "initial": initial, "trials": trials, "archive": report,
            "separate_daemons": True, "separate_cas": True, "independent_reference": False}


if __name__ == "__main__":
    binary, out = sys.argv[1:]
    lab.BIN, lab.OUT = Path(binary).absolute(), Path(out).absolute()
    lab.ROOT = lab.OUT / "archive"
    result = exercise()
    (lab.OUT / "report.json").write_bytes(store.canonical(result) + b"\n")
    print(json.dumps({"matched": result["archive"]["accepted_matched"],
                      "stable_misses": [sum(r["stable_miss"] for r in t["samples"]) for t in result["trials"]]}))
