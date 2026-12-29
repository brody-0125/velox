"""Reuse the receiver PR's host scenarios with the scored executable."""
import importlib.util
import sys
import unittest


def main(binary, tests):
    spec = importlib.util.spec_from_file_location("quality_scenarios", tests)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)

    class Scored(module.MeasurementReplay):
        @classmethod
        def setUpClass(cls):
            cls.binary = binary

        def execute(self, *args, **kwargs):
            decisions = super().execute(*args, **kwargs)
            for row in decisions or []:
                expected = False
                if row["input"] and row["input"]["status"] == "accepted":
                    stream = f'{row["session"]["source_id"]}/{row["channel"]}'
                    view = row["views"][stream]
                    if view["state"] == "fresh":
                        self.assertEqual(view["position"],
                                         [row["session"]["generation"], row["sequence"]])
                        expected = True
                self.assertEqual(row["execution"]["status"],
                                 "evaluated" if expected else "skipped", row["event_index"])
                self.assertEqual("score" in row["execution"], expected)
            return decisions

        def test_t07_t08_queue_age_and_score_boundary(self):
            ms = module.MS
            for capture, expected in [
                (module.measured(0), "expired"),
                (dict(kind="bounded", max_delay_ns=95*ms), None),
                (dict(kind="bounded", max_delay_ns=96*ms), "ttl_uncertain"),
            ]:
                event = module.deliver(1, 120*ms, ingest=115*ms, capture=capture)
                row, = self.execute([event], module.manifest(recovery=1))
                if expected is None:
                    self.assertEqual(row["execution"]["score"], 12500)
                else:
                    self.assertEqual(module.view(row)["reason"], expected)
                    self.assertEqual(row["execution"], dict(status="skipped"))

        def test_t10_withdrawals_reset_score_eligibility(self):
            events = [module.deliver(i, i*module.MS, raw=0,
                       result=dict(kind=kind) if kind else None)
                      for i, kind in enumerate((None, None, None, "temporarily_unavailable",
                                                "disabled", None, None, None), 1)]
            rows = self.execute(events)
            self.assertEqual([r["execution"].get("score") for r in rows],
                             [None, None, 0, None, None, None, None, 0])
            self.assertEqual([module.view(r)["reason"] for r in rows[3:5]],
                             ["temporarily_unavailable", "channel_disabled"])

    suite = unittest.defaultTestLoader.loadTestsFromTestCase(Scored)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    if not result.wasSuccessful() or result.testsRun < 17 or result.skipped:
        raise SystemExit(1)


if __name__ == "__main__":
    main(*sys.argv[1:])
