"""CPU-only checks for the local SQLite archive and offline journal verifier."""
from contextlib import closing
from copy import deepcopy
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import Mock, call, patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
import clock_sources_probe as pair
import clock_recovery_probe as recovery
import clock_path_probe as path_probe
import retention_store as store
import otel_recovery_fixture as queue
import retention_calendar as calendar
import test_otel_recovery as docker_recovery
import test_collector_jaeger as delayed
import time_retention_replay as replay
import verify_retention_history as history


def item(index, state="http-accepted"):
    data = calendar.sample(index)
    ident = store.delivery_id(data)
    return dict(delivery_id=ident, count=2, state=state, wire_sha256=store.digest(data),
                endpoint_sha256=store.digest(store.ENDPOINT.encode()), response_sha256=None,
                primary_file=f".http-v1-medium_window.ndjson-{ident}")


def ledger(items):
    names = ("security_audit", "critical_dcas_sotif", "ota_transition", "medium_window",
             "short_raw", "audit_long")
    groups = [{"class": name + ".ndjson", "uncommitted_files": 0, "uncommitted_bytes": 0,
               "attempts": items if name == "medium_window" else []} for name in names]
    return {"automatic_replay": False, "classes": groups}


class RetentionTests(unittest.TestCase):
    def test_delayed_jaeger_window_bounds_storage_separately_from_event_age(self):
        rows = []
        unit = 10**9
        for s, label, seen in ((0, "admission", None), (2, "stopped", None), (63, "offline-end", None),
                               (64, "empty", [0]), (66, "restored", [32]), (70, "after-restart", [32]),
                               (126, "new-admission", None), (127, "second", [32, 32]),
                               (196, "after-event-age", [32, 32]), (230, "before-restored-expiry", [32, 32]),
                               (261, "after-restored-expiry", [0, 32]), (265, "after-second-restart", [0, 32])):
            age = [s*unit] + ([(s-126)*unit] if s >= 126 else [])
            rows.append(dict(label=label, visible=seen, event_age_ns=age,
                             wall_ns=s*unit, active_ns=s*unit, boot_ns=s*unit))
        delayed.check_window(rows, 60, 180)
        for index, change in ((2, dict(boot_ns=61*unit)), (4, dict(visible=[31])),
                              (8, dict(visible=[0, 32])), (9, dict(wall_ns=246*unit)),
                              (10, dict(active_ns=245*unit)), (11, dict(visible=[32, 32])),
                              (11, dict(event_age_ns=[265*unit, 1]))):
            trial = deepcopy(rows)
            trial[index].update(change)
            with self.assertRaises(RuntimeError):
                delayed.check_window(trial, 60, 180)
        for i in (8, 9):
            rows[i]["visible"] = [0, 32]
        delayed.check_window(rows, 60, 180)

    def test_one_way_delay_must_reach_the_measured_interval(self):
        stats = dict(direction="request", requests=2, replies=2, holds_ns=[75_000_000, 75_000_100])
        ok = dict(root_delay_ns=75_000_000, nts_authenticated=True, last_polls_received=True)
        short = dict(ok, root_delay_ns=30_000)
        self.assertEqual(path_probe.verify_delay(stats, [ok, short, ok], 75, "request"),
                         dict(delayed_packets=2, minimum_hold_ns=75_000_000, median_root_delay_ns=75_000_000))
        for bad in (dict(stats, requests=0), dict(stats, replies=1), dict(stats, direction="reply"),
                    dict(stats, holds_ns=[]), dict(stats, holds_ns=[74_999_999, 75_000_100])):
            with self.assertRaises(ValueError):
                path_probe.verify_delay(bad, [ok], 75, "request")
        with self.assertRaises(ValueError):
            path_probe.verify_delay(stats, [ok, short, short, dict(ok, last_polls_received=False),
                                            dict(ok, nts_authenticated=False), None], 75, "request")
        with self.assertRaises(ValueError):
            path_probe.verify_delay(stats, [None, dict(ok, last_polls_received=False)], 75, "request")

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name)
        self.root = self.base / "active"
        self.copy = self.base / "backup"
        self.peer = calendar.CLIENT

    def save(self, archive, i):
        raw = calendar.sample(i)
        return archive.retain(store.delivery_id(raw), raw, self.peer)

    def test_pair_recovery_deadline_does_not_grant_a_late_reading(self):
        reading = {"time_trusted": True, "evidence": {"sources": 2}}
        for index, (end, allowed) in enumerate(((120_000_000_000, True), (120_000_000_001, False))):
            path = self.base / f"wait-{index}"
            path.mkdir()
            with (patch.object(replay, "OUT", path, create=True),
                  patch.object(recovery.time, "monotonic_ns", side_effect=[0, 100, end]),
                  patch.object(recovery.time, "sleep"),
                  patch.object(pair, "paired", side_effect=[None, (reading, {})])):
                outcome = recovery.await_pair()
            self.assertIs(outcome["pair_confirmed"], allowed)
            self.assertEqual("reading" in outcome, allowed)
            rows = [json.loads(l) for l in (path / "recovery.jsonl").read_bytes().splitlines()]
            self.assertEqual([r["pair_confirmed"] for r in rows], [False, allowed])

    def test_failed_observation_resumes_both_private_servers(self):
        one, two = Mock(), Mock()
        with (patch.object(replay, "OUT", self.base, create=True),
              patch.object(recovery, "observe", side_effect=RuntimeError("stopped"))):
            with self.assertRaisesRegex(RuntimeError, "stopped"):
                recovery.pause(one, two)
        for child in (one, two):
            self.assertEqual(child.send_signal.call_args_list,
                             [call(recovery.signal.SIGSTOP), call(recovery.signal.SIGCONT)])

    def test_two_source_outage_requires_observed_miss_and_stable_roles(self):
        target, other = pair.PRIMARY, pair.PARTNER
        for role, peer in (("*", "+"), ("+", "*")):
            observation = {target: (role, 0o376), other: (peer, 0o377)}
            self.assertTrue(pair.observed_miss(observation, observation, target, role))
            for delta in ({target: (role, 0o377)}, {target: (role, 0o374)}, {other: (peer, 0o376)},
                          {target: (peer, 0o376), other: (role, 0o377)}, {other: ("?", 0o377)}):
                self.assertFalse(pair.observed_miss(observation, observation | delta, target, role))
                self.assertFalse(pair.observed_miss(observation | delta, observation, target, role))

    def test_slow_daemon_teardown_preserves_original_failure(self):
        child = Mock()
        child.poll.return_value = None
        child.wait.side_effect = [subprocess.TimeoutExpired("chronyd", 5), -9]
        with self.assertRaisesRegex(RuntimeError, "probe stopped"):
            try:
                raise RuntimeError("probe stopped")
            finally:
                replay.stop_daemon(child)
        self.assertEqual(child.mock_calls, [
            call.poll(), call.terminate(), call.wait(timeout=5), call.kill(), call.wait()])
        child.reset_mock()
        child.poll.return_value = 0
        replay.stop_daemon(child)
        self.assertEqual(child.mock_calls, [call.poll()])

    def test_soak_watchdog_preserves_uncertainty_without_retry(self):
        stopped = subprocess.TimeoutExpired("retention_probe", replay.SOAK_WATCHDOG)
        with (patch.object(replay, "OUT", self.base, create=True),
              patch.object(replay, "BIN", self.base, create=True), patch.object(replay, "run", side_effect=stopped) as run):
            with self.assertRaises(subprocess.TimeoutExpired):
                replay.timed_probe(144, True)
            run.assert_called_once_with(self.base / "retention_probe", "144", "recheck",
                                        cwd=self.base, timeout=replay.SOAK_WATCHDOG)
        self.assertEqual(json.loads((self.base / "interrupted.json").read_bytes()), {
            "sequence": 144, "error": "TimeoutExpired", "automatic_replay": False,
            "requires_reconciliation": True, "release": "HOLD"})

    def test_delayed_staging_uses_same_supervisor_and_marker_as_soak(self):
        stopped = subprocess.TimeoutExpired("strace", replay.SOAK_WATCHDOG)
        with (patch.object(replay, "OUT", self.base, create=True),
              patch.object(replay, "BIN", self.base, create=True), patch.object(replay, "run", side_effect=stopped) as run):
            with self.assertRaises(subprocess.TimeoutExpired):
                replay.attempt(9, "expired-after-stage", slow_sync=True)
            run.assert_called_once_with(*replay.sender_command(900, slow_sync=True),
                                        cwd=self.base, timeout=replay.SOAK_WATCHDOG)
            self.assertEqual(replay.sender_command(501, recheck=True, paired=True)[-1], "pair")
            with self.assertRaises(ValueError):
                replay.sender_command(501, paired=True)
        marker = json.loads((self.base / "interrupted.json").read_bytes())
        self.assertEqual(marker["sequence"], 900)
        self.assertFalse(marker["automatic_replay"])

    def test_restore_queue_requires_saved_pin_and_unused_destination(self):
        self.root.mkdir(mode=0o700)
        self.copy.mkdir(mode=0o700)
        file = self.root / "queued"
        store.empty_file(file)
        file.write_bytes(b"original")
        saved = queue.inventory(self.root)
        file.write_bytes(b"modified")
        with self.assertRaisesRegex(ValueError, "checkpoint mismatch"):
            queue.recover(self.root, self.copy, saved["sha256"])
        self.assertEqual(list(self.copy.iterdir()), [])
        file.write_bytes(b"original")
        self.assertEqual(queue.recover(self.root, self.copy, saved["sha256"]), saved)
        with self.assertRaisesRegex(ValueError, "empty volume"):
            queue.recover(self.root, self.copy, saved["sha256"])
        (self.copy / "link").symlink_to(file)
        with self.assertRaisesRegex(ValueError, "unsafe storage"):
            queue.inventory(self.copy)

    def test_collector_observations_require_progress_and_offline_silence(self):
        def observe(running, count, elapsed):
            readings = iter([dict(active_ns=0, boottime_ns=0, refusals=1),
                             dict(active_ns=elapsed, boottime_ns=elapsed, refusals=count)])
            with patch.object(docker_recovery.time, "sleep"):
                return docker_recovery.observe_interval(lambda _: json.dumps(next(readings)), 10, running)

        with self.assertRaisesRegex(RuntimeError, "retries stopped"):
            observe(True, 1, 10**10)
        with self.assertRaisesRegex(RuntimeError, "traffic"):
            observe(False, 2, 10**10)
        with self.assertRaisesRegex(RuntimeError, "discontinuity"):
            observe(True, 3, 0)

    def test_exact_profile_rejects_relabeling_duplicate_keys_and_non_probe_content(self):
        good = calendar.sample(0)
        for wire in (b"", b"x" * (store.MAX_WIRE + 1), b"[" * 2000, b"\x80", good + b" ",
                     good.replace(b'"kind":1', b'"kind":1,"kind":1'),
                     good.replace(b'"boolValue":true', b'"boolValue":false'),
                     good.replace(b"retention_probe", b"other"),
                     good.replace(b'"status":{', b'"status":{"private":"no",'),
                     good.replace(b'"code":1', b'"code":true'),
                     good.replace(b"0000000000000002", b"0000000000000001")):
            with self.subTest(wire=wire[:18]), self.assertRaises(ValueError):
                store.delivery_id(wire)
        with store.open_archive(self.root, create=True) as archive:
            with self.assertRaises(ValueError):
                archive.retain("0" * 64, good, self.peer)
            with self.assertRaises(ValueError):
                archive.retain(store.delivery_id(good), good, "unprovisioned")
            self.assertEqual(archive.records, {})

    def test_restore_uses_a_pinned_copy_and_preserves_the_first_receipt(self):
        with store.open_archive(self.root, create=True) as archive:
            receipt = self.save(archive, 1)
            self.save(archive, 2)
            pin = archive.snapshot(self.copy)
            anchor = archive.checkpoint
        self.assertEqual(pin, hashlib.sha256((self.copy / store.DATABASE).read_bytes()).hexdigest())
        recovered = self.base / "restored"
        with self.assertRaises(ValueError):
            store.restore_snapshot(self.copy, "0" * 64, recovered)
        self.assertFalse(recovered.exists())
        self.assertEqual(store.restore_snapshot(self.copy, pin, recovered), anchor)
        with self.assertRaises(FileExistsError):
            store.restore_snapshot(self.copy, pin, recovered)
        with store.open_archive(recovered, checkpoint=anchor) as archive:
            self.assertEqual(receipt, self.save(archive, 1))
            self.assertEqual(len(archive.records), 2)
            self.save(archive, 3)
            self.assertEqual(archive.checkpoint[0], 3)
        self.assertEqual(store.verify_snapshot(self.copy, pin)[0], anchor)

    def test_restart_rejects_same_id_with_changed_body_or_peer(self):
        with store.open_archive(self.root, create=True) as archive:
            self.save(archive, 1)
            anchor = archive.checkpoint
        with store.open_archive(self.root, checkpoint=anchor) as archive:
            for raw, peer in ((calendar.sample(2), self.peer), (calendar.sample(1), "b" * 64)):
                with self.assertRaises(ValueError):
                    archive.retain(store.delivery_id(calendar.sample(1)), raw, peer)
            self.assertEqual(archive.checkpoint, anchor)

    def test_disk_slot_and_payload_limits_never_remove_existing_rows(self):
        raw = calendar.sample(1)
        with store.open_archive(self.root, create=True) as archive:
            self.assertEqual(archive.db.execute("PRAGMA synchronous").fetchone(), (3,))
            self.assertEqual(archive.db.execute("PRAGMA journal_mode").fetchone(), ("delete",))
            receipt = self.save(archive, 1)
            anchor = archive.checkpoint
            for field, maximum in [("MAX_BYTES", len(raw)), ("MAX_ROWS", 1)]:
                with patch.object(store, field, maximum):
                    with self.assertRaises(OverflowError):
                        self.save(archive, 2)
                    self.assertEqual(receipt, self.save(archive, 1))
                    self.assertEqual(archive.checkpoint, anchor)

    def test_sqlite_interruption_rolls_back_before_returning_a_receipt(self):
        with store.open_archive(self.root, create=True) as archive:
            self.save(archive, 1)
            anchor = archive.checkpoint
            archive.db.execute("CREATE TEMP TRIGGER fail BEFORE INSERT ON retained "
                               "BEGIN SELECT RAISE(ABORT, 'simulate storage failure'); END")
            with self.assertRaises(sqlite3.IntegrityError):
                self.save(archive, 2)
            self.assertEqual(archive.checkpoint, anchor)
        with store.open_archive(self.root, checkpoint=anchor) as archive:
            self.assertEqual(len(archive.records), 1)
            self.save(archive, 2)

    def test_corrupt_content_even_with_new_file_digest_and_valid_sqlite_structure(self):
        with store.open_archive(self.root, create=True) as archive:
            self.save(archive, 1)
            self.save(archive, 2)
            pin = archive.snapshot(self.copy)
        path = self.copy / store.DATABASE
        with closing(sqlite3.connect(path)) as db:
            db.execute("UPDATE retained SET client=? WHERE seq=1", ("b" * 64,))
            db.commit()
        with self.assertRaises(ValueError):
            store.verify_snapshot(self.copy, pin)
        with self.assertRaisesRegex(ValueError, "broken chain"):
            store.verify_snapshot(self.copy, store.file_digest(path))
        path.write_bytes(path.read_bytes()[:100])
        with self.assertRaises(ValueError):
            store.verify_snapshot(self.copy, pin)

    def test_external_prefix_detects_a_valid_but_stale_or_shorter_store(self):
        with store.open_archive(self.root, create=True) as archive:
            self.save(archive, 1)
            archive.snapshot(self.copy)
            self.save(archive, 2)
            latest = archive.checkpoint
        with self.assertRaisesRegex(ValueError, "checkpoint missing"):
            with store.open_archive(self.copy, checkpoint=latest):
                self.fail("rollback admitted")
        with closing(sqlite3.connect(self.root / store.DATABASE)) as db:
            db.execute("DELETE FROM retained WHERE seq=2")
            db.commit()
        with self.assertRaisesRegex(ValueError, "checkpoint missing"):
            with store.open_archive(self.root, checkpoint=latest):
                self.fail("truncation admitted")

    def test_private_storage_and_single_writer(self):
        with store.open_archive(self.root, create=True) as archive:
            self.save(archive, 1)
            with self.assertRaises(BlockingIOError):
                with store.open_archive(self.root):
                    self.fail("competing writer")
        file = self.root / store.DATABASE
        alias = self.base / "alias"
        alias.symlink_to(self.root)
        with self.assertRaises(ValueError):
            with store.open_archive(alias):
                self.fail("symlink root")
        for path, mode in [(self.root, 0o750), (file, 0o640)]:
            original = path.stat().st_mode & 0o777
            path.chmod(mode)
            with self.assertRaises(ValueError):
                with store.open_archive(self.root):
                    self.fail("shared storage")
            path.chmod(original)
        os.link(file, self.base / "other")
        with self.assertRaises(ValueError):
            with store.open_archive(self.root):
                self.fail("hard-linked database")
        file.unlink()
        with self.assertRaises(FileNotFoundError):
            with store.open_archive(self.root):
                self.fail("silently reinitialized a missing store")

    def test_offline_inventory_requires_a_bounded_single_link_regular_file(self):
        file = self.base / "ledger.json"
        file.write_bytes(b"{}")
        self.assertEqual(store.journal_bytes(file), b"{}")
        alias = self.base / "other"
        alias.symlink_to(file)
        with self.assertRaises(OSError):
            store.journal_bytes(alias)
        alias.unlink()
        os.link(file, alias)
        with self.assertRaises(ValueError):
            store.journal_bytes(alias)
        alias.unlink()
        os.mkfifo(alias)
        with self.assertRaises(ValueError):
            store.journal_bytes(alias)
        with file.open("r+b") as target:
            target.truncate(8 * 1024 * 1024 + 1)
        with self.assertRaises(ValueError):
            store.journal_bytes(file)

    def test_strict_reconciliation_and_cli_exit_codes(self):
        one, two = item(1), item(2)
        with store.open_archive(self.root, create=True) as archive:
            for i, entry in enumerate([one, two], start=1):
                entry["response_sha256"] = store.digest(self.save(archive, i))
            pin = archive.snapshot(self.copy)
        original = ledger([one, two])
        journal = self.base / "journal.json"
        cmd = [sys.executable, str(ROOT / "retention_store.py"), str(self.copy),
               "--sha256", pin, "--journal", str(journal)]
        journal.write_bytes(store.canonical(original))
        ok = subprocess.run(cmd, check=True, capture_output=True, timeout=10)
        self.assertEqual(json.loads(ok.stdout)["accepted_matched"], 2)
        with self.assertRaises(ValueError):
            store.reconcile(archive.records, ledger([one]))
        for key, value in (("count", 1), ("count", 2.0), ("response_sha256", "1" * 64),
                           ("wire_sha256", "2" * 64), ("endpoint_sha256", "3" * 64),
                           ("primary_file", "other"), ("state", "unknown")):
            with self.assertRaises(ValueError):
                store.reconcile(archive.records, ledger([dict(one, **{key: value}), two]))
        for entries in ([one, two, one], [one, two, item(3)], [one, item(2, "clock-expired")]):
            with self.assertRaises(ValueError):
                store.reconcile(archive.records, ledger(entries))
        for key, value in (("uncommitted_bytes", 1), ("uncommitted_files", 1), ("uncommitted_files", False)):
            malformed = deepcopy(original)
            malformed["classes"][0][key] = value
            with self.assertRaises(ValueError):
                store.reconcile(archive.records, malformed)
        unknown = ledger([one, item(2, "delivery-unknown"), item(3, "delivery-unknown"),
                          item(4, "clock-expired")])
        journal.write_bytes(store.canonical(unknown))
        ambiguous = subprocess.run(cmd, capture_output=True, timeout=10)
        self.assertEqual(ambiguous.returncode, 2)
        self.assertEqual(json.loads(ambiguous.stdout), {"accepted_matched": 1, "unknown_stored": 1,
                         "unknown_absent": 1, "automatic_replay": False, "clock_expired": 1, "release": "HOLD"})
        invalid = store.canonical(original).replace(b'{"automatic_replay":', b'{"automatic_replay":false,"automatic_replay":')
        journal.write_bytes(invalid)
        error = subprocess.run(cmd, capture_output=True, timeout=10)
        self.assertEqual(error.returncode, 1)
        self.assertNotIn(one["delivery_id"].encode(), error.stdout + error.stderr)

    def make_history(self, lost=False, stored=False, accepted_probe=101):
        # Four independently closed SQLite copies. An expired attempt has no
        # receiver row, so checking only the final database would miss its loss.
        entries = []
        points = []
        with store.open_archive(self.root, create=True) as archive:
            for end in range(4):
                if end in (0, 2):
                    probe = accepted_probe if end else 0
                    entry = item(probe)
                    entry["response_sha256"] = store.digest(self.save(archive, probe))
                    entries.append(entry)
                elif end == 1:
                    entries.append(item(100, "clock-expired"))
                elif lost:
                    if stored:
                        self.save(archive, 102)
                    entries.append(item(102, "delivery-unknown"))
                name = f"checkpoint-{end}" if end else "initial"
                pin = archive.snapshot(self.base / name)
                journal = ledger(entries)
                (self.base / (name + ".json")).write_bytes(store.canonical(journal))
                point = dict(store.reconcile(archive.records, journal), committed=len(archive.records),
                             chain_sha256=archive.checkpoint[1], wire_bytes=archive.size, snapshot_sha256=pin)
                if end:
                    point["scheduled_seconds"] = end
                points.append(point)
        states = ("expired-after-stage", "accepted", "no-receipt" if lost else "local-only")
        evidence = dict(sources=1, nts_authenticated=True, last_polls_received=True, reference_age_ns=100,
                        oldest_sample_upper_ns=10**9, correction_ns=1, root_delay_ns=3, root_dispersion_ns=2,
                        bracket_ns=15, max_source_error_ns=4, estimated_error_ns=23)
        samples = [dict(scheduled_seconds=t, elapsed_seconds=t+.1, result=state, evidence=evidence,
                        process_ns=100_000_000) for t, state in enumerate(states, 1)]
        (self.base / "samples.jsonl").write_bytes(b"".join(store.canonical(s) + b"\n" for s in samples))
        summary = dict(requested_seconds=3, active_ns=3_200_000_000, boottime_ns=3_200_000_000,
                       original_backup_reverified=True, restored_at_seconds=2, period_seconds=1,
                       fresh_post_stage_measurement=True, watchdog_seconds=120, skipped_slots=0,
                       slowest_process_ns=100_000_000, over_12_seconds=0, accepted=2, expired=0,
                       expired_after_stage=1, local_only=int(not lost), lost_receipts=int(lost))
        record = dict(first={"result": "accepted", "evidence": evidence, "observations": 1},
                      first_archive=points[0], checkpoints=points[1:],
                      summary=summary)
        doc = dict(release="HOLD", operational_retention=False, real_utc_accuracy=False, soak=record)
        (self.base / "report.json").write_bytes(store.canonical(doc) + b"\n")
        return [sys.executable, "-I", str(ROOT / "verify_retention_history.py"), str(self.base),
                "--seconds", "3", "--policy", "recheck"]

    def test_history_binds_cadence_and_exact_files_to_saved_pin(self):
        cmd = self.make_history()
        record = subprocess.run(cmd + ["--capture"], check=True, capture_output=True, timeout=10)
        data = json.loads(record.stdout)
        self.assertEqual((data["snapshots"], data["accepted_matched"], data["clock_expired"]), (4, 2, 1))
        self.assertFalse(data["checked_against_pin"] or data["automatic_replay"])
        verify = cmd + ["--sha256", data["history_sha256"]]
        checked = subprocess.run(verify, check=True, capture_output=True, timeout=10)
        self.assertTrue(json.loads(checked.stdout)["checked_against_pin"])
        with self.assertRaises(ValueError):
            history.verify_history(self.base, 2, "recheck")
        with self.assertRaises(ValueError):
            history.verify_history(self.base, 3, "single")
        file = self.base / "checkpoint-1.json"
        file.write_bytes(file.read_bytes() + b"\n")
        self.assertEqual(subprocess.run(verify, capture_output=True, timeout=10).returncode, 1)
        file.write_bytes(file.read_bytes().rstrip() + b'\n{"duplicate":true}')
        with self.assertRaises(ValueError):
            history.verify_history(self.base, 3, "recheck")

    def test_prior_clock_must_qualify_even_if_the_final_receipt_matches(self):
        self.make_history()
        probe = json.loads((self.base / "samples.jsonl").read_bytes().splitlines()[1])
        for change in ({"nts_authenticated": False}, {"last_polls_received": False}, {"sources": 0},
                       {"estimated_error_ns": 22}, {"oldest_sample_upper_ns": 300_000_000_001},
                       {"max_source_error_ns": 49_999_983, "estimated_error_ns": 50_000_001}):
            bad = dict(probe["evidence"], **change)
            with self.assertRaises(ValueError):
                history.check_admission(dict(probe, evidence=bad))
        for state in ("accepted", "expired-after-stage", "no-receipt"):
            with self.assertRaises(ValueError):
                history.check_admission(dict(probe, evidence=None, result=state))
        history.check_admission(dict(probe, result="local-only", evidence=None))
        limit = dict(probe["evidence"], max_source_error_ns=49_999_982, estimated_error_ns=50_000_000)
        history.check_admission(dict(probe, evidence=limit))

    def test_history_rejects_replacement_even_with_consistent_checkpoint_totals(self):
        self.make_history()
        path = self.base / "checkpoint-2.json"
        journal = json.loads(path.read_bytes())
        journal["classes"][3]["attempts"][1] = item(50, "clock-expired")
        path.write_bytes(store.canonical(journal))
        with self.assertRaisesRegex(ValueError, "previous receiver or sender record"):
            history.verify_history(self.base, 3, "recheck")

    def test_history_rejects_missing_samples_unfinished_writes_and_earlier_backup_damage(self):
        self.make_history()
        interruption = self.base / "interrupted.json"
        interruption.write_text("{}")
        with self.assertRaisesRegex(ValueError, "interrupted"):
            history.verify_history(self.base, 3, "recheck")
        interruption.unlink()
        samples = self.base / "samples.jsonl"
        original = samples.read_bytes()
        samples.write_bytes(original.split(b"\n", 1)[1])
        with self.assertRaises(ValueError):
            history.verify_history(self.base, 3, "recheck")
        samples.write_bytes(original)
        path = self.base / "checkpoint-1" / store.DATABASE
        path.write_bytes(path.read_bytes()[:100])
        with self.assertRaisesRegex(ValueError, "unexpected snapshot"):
            history.verify_history(self.base, 3, "recheck")

    def test_history_retains_uncertainty_without_replay(self):
        cmd = self.make_history(lost=True)
        output = subprocess.run(cmd + ["--capture"], capture_output=True, timeout=10)
        self.assertEqual(output.returncode, 2)
        data = json.loads(output.stdout)
        self.assertEqual((data["unknown_absent"], data["unknown_stored"]), (1, 0))
        self.assertEqual(data["unconfirmed_samples"],
                         [{"probe": 102, "scheduled_seconds": 3, "present_in_snapshot": False}])
        self.assertFalse(data["automatic_replay"])
        check = subprocess.run(cmd + ["--sha256", data["history_sha256"]], capture_output=True, timeout=10)
        self.assertEqual(check.returncode, 2)
        self.assertEqual(json.loads(check.stdout), dict(data, checked_against_pin=True))

    def test_receipt_lost_after_storage_keeps_probe_unconfirmed(self):
        cmd = self.make_history(lost=True, stored=True)
        output = subprocess.run(cmd + ["--capture"], capture_output=True, timeout=10)
        self.assertEqual(output.returncode, 2)
        data = json.loads(output.stdout)
        self.assertEqual((data["unknown_absent"], data["unknown_stored"], data["accepted_matched"]), (0, 1, 2))
        self.assertEqual(data["unconfirmed_samples"],
                         [{"probe": 102, "scheduled_seconds": 3, "present_in_snapshot": True}])

    def test_probe_sequence_must_match_the_observation_even_with_valid_receipts(self):
        self.make_history(accepted_probe=103)
        with self.assertRaisesRegex(ValueError, "probe outside checkpoint"):
            history.verify_history(self.base, 3, "recheck")

    def test_probe_order_distinguishes_an_unused_slot_from_a_lost_receipt(self):
        rows = [dict(result="no-receipt", scheduled_seconds=60), dict(result="local-only", scheduled_seconds=120),
                dict(result="accepted", scheduled_seconds=240), dict(result="no-receipt", scheduled_seconds=300)]
        records = [("a", {"probe": 100}), ("b", {"probe": 102})]
        journal = {"a": {"state": "delivery-unknown"}, "b": {"state": "http-accepted"}}
        self.assertEqual(history.check_probes(rows, 0, 4, records, journal), [
            {"probe": 100, "scheduled_seconds": 60, "present_in_snapshot": True},
            {"probe": 103, "scheduled_seconds": 300, "present_in_snapshot": False}])
        for bad in (records[::-1], records[:1]*2, [("a", {"probe": 101}), records[1]],
                    [records[0], ("b", {"probe": 103})]):
            with self.assertRaises(ValueError):
                history.check_probes(rows, 0, 4, bad, journal)

    def test_rollover_never_uses_event_time_for_automatic_pruning(self):
        with store.open_archive(self.root, create=True) as archive:
            receipt = self.save(archive, 0)
            self.save(archive, 24 * 3650)
            self.save(archive, 3)
            self.assertEqual(receipt, self.save(archive, 0))
            self.assertEqual(len(archive.records), 3)
        with patch.object(store, "MAX_ROWS", 26):
            result = calendar.exercise(self.base / "calendar")
            self.assertTrue(result["capacity_refused"])
            self.assertEqual((result["batches"], result["spans"]), (26, 52))
            self.assertFalse(result["real_duration_proven"])
