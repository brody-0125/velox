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

    suite = unittest.defaultTestLoader.loadTestsFromTestCase(Scored)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    if not result.wasSuccessful() or result.testsRun < 12 or result.skipped:
        raise SystemExit(1)


if __name__ == "__main__":
    main(*sys.argv[1:])
