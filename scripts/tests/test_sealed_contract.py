"""Exercise the sealed reader contracts independently of the runtime binaries."""
from itertools import product
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from verify_replay_outputs import verify


class SealedContract(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def rows(self, name, values):
        (self.root / (name + ".jsonl")).write_text(
            "".join(json.dumps(v) + "\n" for v in values), encoding="utf-8")

    def bundle(self, ids, emitted):
        n = len(ids)
        for file, data in [
            ("collector", dict(published=n, ipc="sealed_memfd_v1", time_trusted=False,
                               mode="offline_replay", transport_mode="listen_only")),
            ("metrics", dict(processed=n, histogram={"count": n}, remote_exported=False,
                             reported_overruns=0)),
        ]:
            (self.root / (file + ".json")).write_text(json.dumps(data))
        self.diag, self.sentinel = [], []
        for seq, signal in enumerate(ids, 1):
            common = dict(frame_seq=seq, value=10.0, time_trusted=False, reported_overruns=0,
                          ingest_age_ns=0, canon_signal="vehicle_speed_mps" if signal == 101
                          else "wheel_speed_fl_mps")
            self.diag.append(dict(**common, signal_id=signal, signal_quality="OK", ingest_boot_ns=seq))
            self.sentinel.append(dict(**common, quality="OK", score=10000, rule_revision=1,
                                      fallback=False, newly_quarantined=False))
        self.vss = [dict(frame_seq=i, ingest_boot_ns=i, quality="OK", value=36,
                         observed_overruns=0, time_trusted=False, unit="km/h", vss_path="Vehicle.Speed")
                    for i in emitted]
        self.rows("vss", self.vss)
        self.rows("sentinel", self.sentinel)
        self.rows("diag", self.diag)
        self.rows("spool", self.diag)

    def test_projection_is_an_exact_subsequence(self):
        for ids in product((101, 105), repeat=3):
            expected = [i for i, signal in enumerate(ids, 1) if signal == 101]
            for mask in product((False, True), repeat=3):
                emitted = [i for i, selected in enumerate(mask, 1) if selected]
                with self.subTest(ids=ids, emitted=emitted):
                    self.bundle(ids, emitted)
                    if emitted == expected:
                        self.assertEqual(verify(self.root)["projected"], len(expected))
                    else:
                        with self.assertRaises(ValueError):
                            verify(self.root)

    def test_corrupt_outputs(self):
        self.bundle([101], [1])
        self.assertFalse(verify(self.root)["degraded"])
        for name, changes in [
            ("sentinel", dict(fallback=True)),
            ("sentinel", dict(quality="UNKNOWN", value=None, score=None)),
            ("vss", dict(time_trusted=True)),
            ("vss", dict(value=0)),
            ("vss", dict(observed_overruns=1)),
            ("spool", dict(signal_quality="INVALID")),
        ]:
            with self.subTest(reader=name, changes=changes):
                self.bundle([101], [1])
                row = self.diag[0] if name == "spool" else getattr(self, name)[0]
                self.rows(name, [dict(row, **changes)])
                with self.assertRaises(ValueError):
                    verify(self.root)

    def test_late_reader_and_degraded_rule(self):
        self.bundle([101], [1])
        self.rows("sentinel", [dict(self.sentinel[0], fallback=True, newly_quarantined=True,
                                    score=None)])
        self.rows("spool", [dict(self.diag[0], signal_quality="STALE", value=None,
                                 ingest_age_ns=100_000_001)])
        self.rows("vss", [dict(self.vss[0], quality="STALE", value=None)])
        self.assertTrue(verify(self.root)["degraded"])
        self.rows("vss", [])
        with self.assertRaises(ValueError):
            verify(self.root)
