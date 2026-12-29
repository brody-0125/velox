"""Private Linux integration harness. Enter via test-time-retention.sh only."""
import argparse
from contextlib import contextmanager
from http.client import HTTPSConnection
import http.server
import json
import multiprocessing
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import sqlite3
import ssl
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import retention_store as store

RUN = Path("/run")
TLS = RUN / "velox-runtime"
NTS = RUN / "velox-time"
SOAK_WATCHDOG = 120  # Supervises probe processes, never the time or HTTP grant.


def run(*cmd, cwd=None, timeout=12):
    return subprocess.run(cmd, check=True, stdout=subprocess.PIPE, cwd=cwd, timeout=timeout).stdout


def issue(root, names):
    """Separate temporary CAs for clock and telemetry. No validity overrides."""
    root.mkdir(mode=0o700)

    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=root, check=True, timeout=10,
                       stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

    key = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes"]
    openssl("req", "-x509", *key, "-days", "2", "-subj", f"/CN={root.name}",
            "-keyout", "ca.key", "-addext", "basicConstraints=critical,CA:TRUE,pathlen:0",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign", "-out", "ca.pem")
    for name, ip in names.items():
        openssl("req", "-new", *key, "-subj", f"/CN={name}", "-keyout", f"{name}.key",
                "-out", "request")
        ext = "basicConstraints=CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage="
        ext += f"serverAuth\nsubjectAltName=IP:{ip}" if ip else "clientAuth"
        (root / "ext").write_text(ext + "\n")
        openssl("x509", "-req", "-in", "request", "-extfile", "ext", "-days", "2",
                "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-out", f"{name}.pem")
    (root / "ca.key").unlink()


def setup():
    require = store.require
    require(os.getpid() == 1 and os.path.ismount("/run/velox-full"), "use the namespace wrapper")
    require({iface for _, iface in socket.if_nameindex()} == {"lo"}, "network isolation")
    issue(TLS, {"receiver": "192.0.2.3", "sender": None, "other": None})
    issue(NTS, {"clock": "192.0.2.1,IP:192.0.2.4"})
    shutil.copyfile(TLS / "ca.pem", NTS / "wrong.pem")
    NTS.chmod(0o750)
    shutil.chown(NTS, group="_chrony")
    for file in ("ca.pem", "clock.pem", "clock.key", "wrong.pem"):
        shutil.chown(NTS / file, group="_chrony")
        (NTS / file).chmod(0o640)
    for service in ("chrony", "upstream"):
        path = RUN / service
        path.mkdir(mode=0o700)
        shutil.chown(path, user="_chrony", group="_chrony")


def stop_daemon(proc):
    """Reap this namespace's child even if graceful shutdown takes too long."""
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()


@contextmanager
def daemon(name, config):
    path = NTS / (name + ".conf")
    path.write_text(f"cmdport 0\npidfile /run/{name}/pid\nbindcmdaddress /run/{name}/chronyd.sock\n"
                    + config, encoding="ascii")
    with subprocess.Popen(["chronyd", "-d", "-x", "-4", "-f", path]) as proc:
        def ready():
            if proc.poll() is not None:
                raise RuntimeError(f"{name} stopped during startup ({proc.returncode})")
            return (RUN / name / "chronyd.sock").is_socket()

        try:
            wait_for(ready, "chronyd startup")
            yield proc
        finally:
            stop_daemon(proc)


def upstream(*, relay=False):
    return daemon("upstream", """local stratum 2
port 123
allow 192.0.2.0/24
ntsservercert /run/velox-time/clock.pem
ntsserverkey /run/velox-time/clock.key
""" + ("ntsntpserver 192.0.2.4\n" if relay else ""))


def client(mode="nts"):
    cert = "wrong.pem" if mode == "wrong-ca" else "ca.pem"
    auth = "" if mode == "plain" else "nts certset 1"
    if mode == "biased":
        auth += " offset 0.080"
    extra = ""
    if mode in ("mixed", "dual"):
        # Two addresses of one test server, not independent clocks. Force
        # the negative control to combine an unauthenticated contributor.
        second = auth if mode == "dual" else ""
        extra = (f"server 192.0.2.4 {second} iburst minpoll 0 maxpoll 0\n"
                 "minsources 2\ncombinelimit 100\n")
        if mode == "mixed":
            extra += "authselectmode ignore\n"
    return daemon("chrony", f"""{extra}server 192.0.2.1 {auth} iburst minpoll 0 maxpoll 0
bindacqaddress 192.0.2.2
port 0
nosystemcert
ntstrustedcerts 1 /run/velox-time/{cert}
""")


def wait_for(probe, label, seconds=18):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        result = probe()
        if result:
            return result
        time.sleep(.1)
    raise RuntimeError(f"unobserved condition: {label}")


def crash():
    os.kill(os.getpid(), signal.SIGKILL)


class Receiver(http.server.BaseHTTPRequestHandler):
    """Only this fixed, mutually authenticated probe profile is accepted."""

    def log_message(self, *_args):
        pass

    def do_POST(self):
        peer = store.digest(self.connection.getpeercert(binary_form=True))
        if peer != self.server.pin:
            self.send_error(403)
            return
        headers = {"Content-Type": "application/json", "X-Velox-Receipt": "commit-v1",
                   "X-Velox-Priority": "normal", "Host": "192.0.2.3:4318"}
        length = self.headers.get_all("Content-Length", [])
        keys = self.headers.get_all("Idempotency-Key", [])
        if (self.path != "/v1/traces" or "Transfer-Encoding" in self.headers
                or "Content-Encoding" in self.headers or len(keys) != 1
                or not store.DIGEST.fullmatch(keys[0]) or len(length) != 1
                or not re.fullmatch("[1-9][0-9]{0,4}", length[0]) or int(length[0]) > store.MAX_WIRE
                or any(self.headers.get_all(k) != [v] for k, v in headers.items())):
            self.send_error(400)
            return
        wire = self.rfile.read(int(length[0]))
        if len(wire) != int(length[0]):
            return
        try:
            receipt = self.server.archive.retain(keys[0], wire, peer)
        except ValueError:
            self.send_error(409)
            return
        except (OverflowError, sqlite3.Error, OSError):
            self.send_error(503)
            self.server.failed = True
            return
        if self.server.fault == "after-commit":
            crash()
        if self.server.fault == "plain-ack":
            receipt = b"{}"
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(receipt)))
        self.end_headers()
        self.wfile.write(receipt)


class Listener(http.server.HTTPServer):
    def get_request(self):
        conn, addr = super().get_request()
        conn.settimeout(4)
        try:
            return self.context.wrap_socket(conn, server_side=True), addr
        except OSError:
            conn.close()
            raise


def serve(root, checkpoint, fault, ready):
    with store.open_archive(root, checkpoint=checkpoint) as archive:
        if fault == "before-commit":
            archive.db.set_trace_callback(lambda sql: crash() if sql == "COMMIT" else None)
        with Listener(("192.0.2.3", 4318), Receiver) as listener:
            tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            tls.load_cert_chain(TLS / "receiver.pem", TLS / "receiver.key")
            tls.load_verify_locations(TLS / "ca.pem")
            tls.verify_mode = ssl.CERT_REQUIRED
            listener.context = tls
            listener.pin = store.digest(ssl.PEM_cert_to_DER_cert((TLS / "sender.pem").read_text()))
            listener.archive = archive
            listener.fault = fault
            listener.failed = False
            ready.set()
            while not listener.failed:
                listener.handle_request()


@contextmanager
def receiver(root, checkpoint=None, fault=None, startup_timeout=10):
    ctx = multiprocessing.get_context("fork")
    ready = ctx.Event()
    child = ctx.Process(target=serve, args=(root, checkpoint, fault, ready))
    child.start()
    try:
        store.require(ready.wait(startup_timeout) and child.is_alive(), "receiver startup")
        yield
        if fault in {"before-commit", "after-commit"}:
            child.join(5)
            store.require(child.exitcode == -signal.SIGKILL, "crash not observed")
        else:
            store.require(child.is_alive(), "receiver failed")
    finally:
        if child.is_alive():
            child.kill()
        child.join(5)


def clock():
    sample = json.loads(run(BIN / "clock_evidence"))
    store.require(sample["utc_released"] is sample["time_trusted"]
                  and sample["max_error_ns"] == 50_000_000, "clock disclosure policy")
    return sample


def selected():
    sample = clock()
    return sample if sample["time_trusted"] else None


def sender_command(seq, expire=False, slow_sync=False, recheck=False, paired=False):
    store.require(not paired or (recheck and not expire), "pair mode requires remeasurement")
    mode = "pair" if paired else "recheck"
    args = ["expire"] if expire else [mode] if recheck else []
    # Delay completion of the probe's first real fsync. Limit tracing to
    # this child and discard it. No database or clock result is stubbed.
    prefix = ["strace", "-f", "-qq", "-e", "trace=fsync", "-o", "/dev/null",
              "--inject=fsync:delay_exit=350ms:when=1"] if slow_sync else []
    return [*prefix, BIN / "retention_probe", str(seq), *args]


def run_probe(seq, cmd, timeout=SOAK_WATCHDOG):
    try:
        return json.loads(run(*cmd, cwd=OUT, timeout=timeout))
    except (subprocess.SubprocessError, OSError, ValueError) as error:
        # A timed-out process can have reached any persistence stage. Never
        # infer a disposition from the exit status or replay the attempt.
        note = {"sequence": seq, "error": type(error).__name__, "release": "HOLD",
                "automatic_replay": False, "requires_reconciliation": True}
        try:
            (OUT / "interrupted.json").write_bytes(store.canonical(note) + b"\n")
        except OSError:
            error.add_note("Could not write the interruption marker")
        raise


def send(seq, timeout=SOAK_WATCHDOG, **kwargs):
    return run_probe(seq, sender_command(seq, **kwargs), timeout)


def stop_during_staging(clock_client):
    # Terminate only the isolated client we launched, after a successful
    # preflight and before the intentionally slow journal fsync completes.
    for seq in range(1100, 1110):
        cmd = sender_command(seq, slow_sync=True, recheck=True)
        with subprocess.Popen(cmd, cwd=OUT, stdout=subprocess.PIPE) as proc:
            deadline = time.monotonic() + 10
            while proc.poll() is None and time.monotonic() < deadline:
                if any((OUT / "primary").glob(".pending-medium_window.ndjson.*")):
                    stop_daemon(clock_client)
                    break
                time.sleep(.005)
            out, _ = proc.communicate(timeout=SOAK_WATCHDOG)
            result = json.loads(out)
            if clock_client.poll() is not None:
                store.require(result["result"] == "expired-after-stage", "clock loss during commit")
                return result
            store.require(result["result"] in {"local-only", "expired"}, "staging barrier missed")
    raise RuntimeError("could not observe a staged transaction")


def attempt(seq, expected, recheck=False, slow_sync=False, timeout=SOAK_WATCHDOG, paired=False):
    # An unavailable measurement may only produce a *different* local-only
    # observation. Never retry a staged delivery, regardless of its outcome.
    for index in range(10):
        result = send(100 * seq + index, expire=expected == "expired",
                      slow_sync=slow_sync, recheck=recheck, paired=paired, timeout=timeout)
        if expected == "local-only":
            store.require(result["result"] == expected, "must keep untrusted probe local")
        if result["result"] == expected:
            return dict(result, observations=index + 1)
        store.require(result["result"] in {"local-only", "expired", "expired-after-stage"},
                      "unexpected probe outcome")
        time.sleep(.15)
    raise RuntimeError("no usable measurement")


def checkpoint(root, label, prior):
    dest = OUT / label
    with store.open_archive(root, checkpoint=prior) as archive:
        pin = archive.snapshot(dest)
        head = archive.checkpoint
    journal = run(BIN / "reconcile_http", OUT / "primary", OUT / "fallback", timeout=SOAK_WATCHDOG)
    (OUT / (label + ".json")).write_bytes(journal)
    restored, size, records = store.verify_snapshot(dest, pin)
    store.require(restored == head, "restore state")
    report = store.reconcile(records, json.loads(journal))
    return {"snapshot_sha256": pin, "committed": head[0], "chain_sha256": head[1],
            "wire_bytes": size, **report}, head


def reject_wrong_peer_and_binding():
    # Same test CA, different client certificate. A valid chain alone is
    # insufficient for admission. A valid identity cannot relabel a probe.
    wire = store.wire_for(9000, 1_800_000_000_000_000_000, 3)
    statuses = {}
    for peer, expected, key in (("other", 403, store.delivery_id(wire)), ("sender", 409, "0" * 64)):
        tls = ssl.create_default_context(cafile=TLS / "ca.pem")
        tls.load_cert_chain(TLS / f"{peer}.pem", TLS / f"{peer}.key")
        conn = HTTPSConnection("192.0.2.3", 4318, context=tls, timeout=4)
        try:
            conn.request("POST", "/v1/traces", body=wire, headers={
                "Content-Type": "application/json", "X-Velox-Receipt": "commit-v1",
                "X-Velox-Priority": "normal", "Idempotency-Key": key})
            status = conn.getresponse().status
            store.require(status == expected, "unexpected collector admission")
            statuses[peer] = status
        finally:
            conn.close()
    return statuses


def faults():
    results = {}
    with upstream() as server:
        with client("wrong-ca"):
            # Wait for an actual failed NTS-KE attempt, not just daemon startup.
            def failed_ke():
                fields = run("chronyc", "-n", "-c", "authdata").decode().strip().split(",")
                return len(fields) >= 9 and fields[1] == "NTS" and int(fields[6]) > 0 and fields[8] == "0"
            wait_for(failed_ke, "untrusted authority")
            results["wrong_ca"] = clock()
            store.require(not results["wrong_ca"]["time_trusted"], "wrong NTS CA")
        with client("plain"):
            def plain():
                sample = clock()
                data = sample["evidence"]
                return sample if data and data["estimated_error_ns"] < 50_000_000 else None

            results["plain"] = wait_for(plain, "unauthenticated NTP")
            store.require(not results["plain"]["time_trusted"]
                          and not results["plain"]["evidence"]["nts_authenticated"], "plain NTP")
            results["untrusted"] = attempt(1, "local-only")
        with client("biased"):
            def biased():
                sample = clock()
                data = sample["evidence"]
                if (data and data["nts_authenticated"] and 75_000_000 < data["correction_ns"] < 85_000_000
                        and data["estimated_error_ns"] - data["correction_ns"] < 50_000_000):
                    return sample
                return None

            results["biased"] = wait_for(biased, "80 ms correction")
            store.require(not results["biased"]["time_trusted"], "over-budget source accepted")
        for mode in ("dual", "mixed"):
            with client(mode):
                def combined():
                    sample = clock()
                    data = sample["evidence"]
                    if (data and data["sources"] == 2 and data["last_polls_received"]
                            and data["estimated_error_ns"] < 50_000_000):
                        if mode == "mixed" or sample["time_trusted"]:
                            return sample
                    return None

                pair = results[mode] = wait_for(combined, f"two sources ({mode})")
                store.require(pair["evidence"]["nts_authenticated"] == (mode == "dual")
                              and pair["time_trusted"] == (mode == "dual"), "combined trust")
        with client() as clock_client:
            wait_for(selected, "NTS before interruption")
            with receiver(ROOT):
                results["interrupted_clock"] = stop_during_staging(clock_client)
        with client():
            results["synced"] = wait_for(selected, "local NTS")
            with receiver(ROOT):
                results["denials"] = reject_wrong_peer_and_binding()
                results["first"] = attempt(2, "accepted")
                results["expired"] = attempt(3, "expired")
                results["slow_storage"] = attempt(9, "expired-after-stage", slow_sync=True)
                results["remeasured"] = attempt(10, "accepted", recheck=True, slow_sync=True)
            results["first_archive"], anchor = checkpoint(ROOT, "early", None)
            store.require(anchor[0] == 2 and results["first_archive"]["clock_expired"] >= 2,
                          "wrong initial count or missing expiry")
            stop_daemon(server)

            def lost():
                sample = clock()
                data = sample["evidence"]
                return sample if data and not data["last_polls_received"] else None

            results["lost_poll"] = wait_for(lost, "missed NTP reply")
            store.require(not results["lost_poll"]["time_trusted"], "stale trust after lost response")
            results["during_loss"] = attempt(4, "local-only")
    with upstream(), client():
        results["resynced"] = wait_for(selected, "reacquired NTS")
        for i, (fault, expected) in enumerate([
                ("before-commit", "no-receipt"), ("after-commit", "no-receipt"),
                ("plain-ack", "invalid-receipt"), (None, "accepted")], 5):
            with receiver(ROOT, anchor, fault):
                results[fault or "recovered"] = attempt(i, expected)
    results["restored"], _ = checkpoint(ROOT, "late", anchor)
    r = results["restored"]
    store.require((r["accepted_matched"], r["unknown_stored"], r["unknown_absent"]) == (3, 2, 1),
                  "unexpected crash reconciliation")
    store.verify_snapshot(OUT / "early", results["first_archive"]["snapshot_sha256"])
    return results


def disk_full():
    root = RUN / "velox-full" / "db"
    peer = "a" * 64
    with store.open_archive(root, create=True) as archive:
        for i in range(128):
            wire = store.wire_for(i, 1_800_000_000_000_000_000, i)
            try:
                archive.retain(store.delivery_id(wire), wire, peer)
            except sqlite3.OperationalError as exc:
                store.require(exc.sqlite_errorcode == sqlite3.SQLITE_FULL, "unexpected disk error")
                break
        else:
            raise RuntimeError("no disk exhaustion")
        anchor = archive.checkpoint
    with store.open_archive(root, checkpoint=anchor) as archive:
        store.require(0 < i == len(archive.records), "prefix lost at disk exhaustion")
        dest = OUT / "rescued"
        pin = archive.snapshot(dest)
    store.require(store.verify_snapshot(dest, pin)[0] == anchor, "disk recovery failed")
    with store.open_archive(dest, checkpoint=anchor) as replacement:
        replacement.retain(store.delivery_id(wire), wire, peer)
        store.require(replacement.checkpoint[0] == i + 1, "could not resume on replacement")
    return {"sqlite_full": True, "committed_before": i, "reopened": i, "replacement": i + 1}


def timed_probe(sequence, recheck):
    start = time.monotonic_ns()
    result = send(sequence, recheck=recheck)
    return dict(result, process_ns=time.monotonic_ns() - start)


def soak(seconds, recheck=True):
    """Real elapsed time, distinct samples and repeated cold opens. Never advance the host clock."""
    period = min(60, max(1, seconds // 10))
    block = min(3600, max(period, seconds // 3))
    checkpoints = []
    accepted = local = expired = after_stage = lost_receipt = 0
    current = ROOT
    switched = None
    with upstream() as reference, client() as observer, (OUT / "samples.jsonl").open("xb") as log:
        wait_for(selected, "initial NTS")
        with receiver(ROOT, startup_timeout=SOAK_WATCHDOG):
            first = attempt(0, "accepted", recheck=recheck, timeout=SOAK_WATCHDOG)
            accepted += 1
        start = time.monotonic_ns()
        boot = time.clock_gettime_ns(time.CLOCK_BOOTTIME)
        first_copy, anchor = checkpoint(current, "initial", None)
        after_stage = first_copy["clock_expired"]
        initial = anchor
        due = period
        seq = 100
        end = 0
        late = skipped = slowest = 0
        while end < seconds:
            end = min(seconds, end + block)
            with receiver(current, anchor, startup_timeout=SOAK_WATCHDOG):
                while True:
                    remaining = min(due, end) - (time.monotonic_ns() - start) / 1e9
                    if remaining > 0:
                        time.sleep(remaining)
                    scheduled = min(due, end)
                    result = timed_probe(seq, recheck)
                    seq += 1
                    elapsed = (time.monotonic_ns() - start) / 1e9
                    state = result["result"]
                    store.require(state in ("accepted", "local-only", "expired", "expired-after-stage",
                                            "no-receipt"), "unexpected receipt")
                    accepted += state == "accepted"
                    local += state == "local-only"
                    expired += state == "expired"
                    after_stage += state == "expired-after-stage"
                    lost_receipt += state == "no-receipt"
                    slowest = max(slowest, result["process_ns"])
                    late += result["process_ns"] > 12 * 10**9
                    log.write(store.canonical(dict(result, scheduled_seconds=scheduled,
                                                   elapsed_seconds=round(elapsed, 3))) + b"\n")
                    log.flush()
                    next_due = int(elapsed // period + 1) * period
                    skipped += max(0, (min(next_due, seconds + period) - due) // period - 1)
                    due = next_due
                    if elapsed >= end:
                        break
            label = f"checkpoint-{end}"
            store.require(reference.poll() is None and observer.poll() is None, "time service stopped")
            report, anchor = checkpoint(current, label, anchor)
            store.require(report["accepted_matched"] == accepted
                          and report["committed"] == accepted + report["unknown_stored"]
                          and report["clock_expired"] == after_stage
                          and report["unknown_absent"] + report["unknown_stored"] == lost_receipt,
                          "incomplete retained set")
            if switched is None and seconds / 2 <= end < seconds:
                current = OUT / "restored"
                restored = store.restore_snapshot(OUT / label, report["snapshot_sha256"], current)
                store.require(restored == anchor, "recovery point mismatch")
                switched = end
            checkpoints.append(dict(report, scheduled_seconds=end))
            print(json.dumps(checkpoints[-1]), flush=True)
        store.require(store.verify_snapshot(OUT / "initial", first_copy["snapshot_sha256"])[0] == initial,
                      "initial backup changed")
        with store.open_archive(current, checkpoint=initial) as final:
            store.require(final.checkpoint == anchor, "initial prefix or final chain changed")
        active = time.monotonic_ns() - start
        elapsed_boot = time.clock_gettime_ns(time.CLOCK_BOOTTIME) - boot
        store.require(active >= seconds * 10**9 and accepted > 1, "incomplete observation")
    return {"first": first, "first_archive": first_copy, "checkpoints": checkpoints,
            "summary": {"active_ns": active, "boottime_ns": elapsed_boot, "period_seconds": period,
                        "fresh_post_stage_measurement": recheck, "watchdog_seconds": SOAK_WATCHDOG,
                        "slowest_process_ns": slowest, "over_12_seconds": late, "skipped_slots": skipped,
                        "requested_seconds": seconds, "accepted": accepted, "local_only": local,
                        "expired": expired, "expired_after_stage": after_stage,
                        "lost_receipts": lost_receipt, "restored_at_seconds": switched,
                        "original_backup_reverified": True}}


def main(seconds, recheck=True):
    setup()
    OUT.mkdir(mode=0o700)
    with store.open_archive(ROOT, create=True):
        pass
    result = {"scope": "isolated synthetic Linux", "release": "HOLD", "real_utc_accuracy": False,
              "disk": disk_full(), "operational_retention": False}
    if seconds:
        result["soak"] = soak(seconds, recheck)
    else:
        result["faults"] = faults()
    (OUT / "report.json").write_bytes(store.canonical(result) + b"\n")
    print(json.dumps(result))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin", type=Path)
    parser.add_argument("out", type=Path)
    runs = parser.add_mutually_exclusive_group()
    runs.add_argument("--soak-seconds", type=int, default=0)
    runs.add_argument("--soak-single-seconds", type=int, default=0)
    args = parser.parse_args()
    seconds = args.soak_seconds or args.soak_single_seconds
    if not 0 <= seconds <= 86400:
        parser.error("soak must be in 0..86400 seconds")
    BIN, OUT = args.bin.absolute(), args.out.absolute()
    ROOT = OUT / "archive"
    main(seconds, not args.soak_single_seconds)
