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
import lab_retention as store
import otel_recovery_fixture as queue
import retention_calendar as calendar
import test_otel_recovery as docker_lab
import time_retention_lab as lab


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

    def test_slow_daemon_teardown_preserves_original_failure(self):
        child = Mock()
        child.poll.return_value = None
        child.wait.side_effect = [subprocess.TimeoutExpired("chronyd", 5), -9]
        with self.assertRaisesRegex(RuntimeError, "probe stopped"):
            try:
                raise RuntimeError("probe stopped")
            finally:
                lab.stop_daemon(child)
        self.assertEqual(child.mock_calls, [
            call.poll(), call.terminate(), call.wait(timeout=5), call.kill(), call.wait()])
        child.reset_mock()
        child.poll.return_value = 0
        lab.stop_daemon(child)
        self.assertEqual(child.mock_calls, [call.poll()])

    def test_soak_watchdog_preserves_uncertainty_without_retry(self):
        stopped = subprocess.TimeoutExpired("retention_probe", lab.SOAK_WATCHDOG)
        with patch.object(lab, "OUT", self.base, create=True), patch.object(lab, "send", side_effect=stopped) as send:
            with self.assertRaises(subprocess.TimeoutExpired):
                lab.timed_probe(144, True)
            send.assert_called_once_with(144, recheck=True, timeout=lab.SOAK_WATCHDOG)
        self.assertEqual(json.loads((self.base / "interrupted.json").read_bytes()), {
            "sequence": 144, "error": "TimeoutExpired", "automatic_replay": False,
            "requires_reconciliation": True, "release": "HOLD"})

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
            with patch.object(docker_lab.time, "sleep"):
                return docker_lab.observe_interval(lambda _: json.dumps(next(readings)), 10, running)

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
        cmd = [sys.executable, str(ROOT / "lab_retention.py"), str(self.copy),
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
