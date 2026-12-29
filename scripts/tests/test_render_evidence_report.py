import copy
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from zipfile import ZipFile

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import evidence_report_baseline as history
import render_evidence_report as report

REPO = "owner/demo"
OLD, NEW = "a" * 40, "b" * 40


def fixture(sha):
    return {
        "mode": "full", "release_decision": "HOLD",
        "checkout": {"event": "workflow_dispatch", "sha": sha, "status": "PASS", "runner": {
            "RUNNER_OS": "Linux", "RUNNER_ARCH": "X64", "ImageOS": "ubuntu24", "ImageVersion": "20261201.1",
        }},
        "benchmarks": {"status": "MEASURED", "rustc": "rustc 1.100.1"},
        "catalog": {kind: [{"path": f"bench/{kind}.rs", "sha256": "a" * 64}]
                    for kind in ("ring_hot_path", "dictionary_benchmark")},
        "runtime_contract_coverage": {"rows": [{"id": "VELOX-EV-004", "status": "PARTIAL", "purpose": "Host only"}]},
    }


def measurements():
    ring = {k: {"samples": 100, "readers": index, "operations_per_second": 500, "p95_ns": 10, "p99_ns": 10}
            for index, k in enumerate(report.RING[:-1])}
    ring[report.RING[-1]] = {"produced": 10, "capacity": 3, "first_retained_value": 7, "reported_overruns": 7}
    return {
        "ring": {"scope": "single-thread in-process", "conditions": ring},
        "dictionary": {"scope": "synthetic local host", "training_seed": 1, "holdout_seed": 2,
                       "training_batches": 10, "holdout_batches": 4, "input_bytes": 100,
                       "levels": [{"level": i, "verified_batches": 4, "baseline_compressed_bytes": 30,
                                   "dict_compressed_bytes": 20, "baseline_compress_ns": 1000, "dict_compress_ns": 1500}
                                  for i in (1, 2, 3)]},
    }


def zipped(coverage, bench, extra=None):
    out = io.BytesIO()
    with ZipFile(out, "w") as z:
        z.writestr("coverage.json", json.dumps(coverage))
        z.writestr("benchmarks.json", json.dumps(bench))
        if extra:
            z.writestr(extra, "unexpected")
    return out.getvalue()


class ReportTests(unittest.TestCase):
    def test_comparable_historical_and_separate_within_run(self):
        old, new = fixture(OLD), fixture(NEW)
        past, bench = measurements(), measurements()
        name = report.RING[0]
        bench["ring"]["conditions"][name]["p95_ns"] = 15
        entries = dict((t, (notes, tab)) for t, notes, tab in report.compose(new, {}, bench, (old, past, 42), None, NEW))
        historical = entries["Historical performance comparison"][1][1]
        self.assertIn((f"{name} (p95 ns)", "10", "15", "+50.00%"), historical)
        within = entries["Within-run dictionary control"][1][1][0]
        self.assertEqual(within[1:4], ("30", "20", "-33.33%"))
        self.assertEqual(within[6], "+50.00%")

    def test_performance_fails_closed_when_inputs_differ(self):
        old, past = fixture(OLD), measurements()
        for mutate, kind in [
            (lambda c, m: c.update(mode="refresh"), "ring"),
            (lambda c, m: c["checkout"]["runner"].update(ImageVersion="other"), "ring"),
            (lambda c, m: c["benchmarks"].update(rustc="different"), "dictionary"),
            (lambda c, m: c["catalog"].pop("ring_hot_path"), "ring"),
            (lambda c, m: m["ring"]["conditions"].pop(report.RING[-1]), "ring"),
            (lambda c, m: m["dictionary"].update(training_seed=2), "dictionary"),
            (lambda c, m: m["dictionary"]["levels"][1].update(verified_batches=True), "dictionary"),
            (lambda c, m: c["benchmarks"].update(status="ERROR"), "dictionary"),
        ]:
            with self.subTest(kind=kind):
                current, new = fixture(NEW), copy.deepcopy(past)
                mutate(current, new)
                self.assertFalse(report.performance_eligible(old, current, past, new, kind)[0])

    def test_report_cli_escape_partial_no_history_and_preserve_raw(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            coverage = fixture(NEW)
            coverage["benchmarks"].update(status="ERROR", stage="benchmark", partial_artifact=True)
            coverage["runtime_contract_coverage"]["rows"][0]["reason"] = "<script>alert(1)</script>![x](https://bad.invalid)"
            raw = json.dumps(coverage)
            (root / "coverage.json").write_text(raw)
            (root / "benchmarks.json").write_text(json.dumps(measurements()))
            env = dict(os.environ, GITHUB_SHA=NEW, GITHUB_EVENT_NAME="pull_request")
            subprocess.run([sys.executable, str(SCRIPTS / "render_evidence_report.py"), str(root)], env=env, check=True)
            html = (root / "report.html").read_text()
            md = (root / "report.md").read_text()
            self.assertEqual((root / "coverage.json").read_text(), raw)
            self.assertNotIn("<script>", html)
            self.assertIn("&lt;script&gt;", html)
            self.assertNotIn("![x]", md)
            self.assertIn("AS-IS unavailable", html)
            self.assertIn("Retained", html)
            self.assertIn("ERROR", html)
            self.assertIn("Within-run dictionary control", md)
            self.assertIn("Performance graphs", html)
            self.assertIn("Current ring throughput", html)
            self.assertNotIn("Historical ring p95", html)
            self.assertIn("No historical delta", md)

    def test_rustsec_prior_current_requires_same_complete_snapshot(self):
        prior, current = fixture(OLD), fixture(NEW)
        def scan(package, db="c" * 40):
            return {"status": "FINDINGS", "tool": "cargo-audit 0.22.0", "archive_sha256": "d" * 64,
                    "advisory_db_commit": db, "vulnerability_count": 1, "warning_count": 0, "findings_omitted": 0,
                    "findings": [{"kind": "vulnerability", "package": package, "version": "1.2.3",
                                  "advisory_id": "RUSTSEC-2020-0001"}]}
        prior["rustsec"], current["rustsec"] = scan("prior-demo"), scan("current-demo")
        entries = dict((t, (notes, tab)) for t, notes, tab in report.compose(
            current, {}, {}, (prior, {}, 40), None, NEW))
        observations = entries["Dependency observations"][1][1]
        self.assertIn(("Outcome", "FINDINGS", "FINDINGS"), observations)
        self.assertIn(("Advisory DB commit", "c" * 40, "c" * 40), observations)
        findings = entries["RustSec finding changes"][1][1]
        self.assertEqual([(row[0], row[2]) for row in findings],
                         [("Newly listed", "current-demo"), ("No longer listed", "prior-demo")])
        self.assertIn("no prior", report.finding_changes(prior["rustsec"], current["rustsec"], False)[1].lower())
        for replacement, expected in (
            (scan("current-demo", "b" * 40), "not attributed"),
            (current["rustsec"] | {"status": "ERROR", "findings": []}, "did not complete"),
            (current["rustsec"] | {"findings_omitted": 1}, "incomplete"),
            (current["rustsec"] | {"findings_omitted": False}, "incomplete"),
            (current["rustsec"] | {"warning_count": 1}, "inconsistent"),
        ):
            with self.subTest(replacement=replacement):
                diff, reason = report.finding_changes(prior["rustsec"], replacement, True)
                self.assertIsNone(diff)
                self.assertIn(expected, reason)
        clean = current["rustsec"] | {"status": "NO_FINDINGS", "vulnerability_count": 0, "findings": []}
        diff, reason = report.finding_changes(prior["rustsec"], clean, True)
        self.assertIsNone(reason)
        self.assertEqual((len(diff[0]), len(diff[1])), (0, 1))

    def test_graphs_preserve_workload_units_and_history_gates(self):
        c, raw = fixture(NEW), measurements()
        titles = lambda graphs: [graph[0] for graph in graphs]
        actual = report.performance_charts(c, raw, None)
        self.assertEqual(titles(actual), ["Current ring latency", "Current ring throughput",
                                         "Within-run dictionary size", "Within-run dictionary compression time"])
        self.assertEqual([x[1] for x in actual], ["ns", "operations/s", "bytes", "ns"])
        self.assertEqual(len(report.performance_charts(c, raw, (fixture(OLD), measurements(), 42))), 9)
        different = fixture(OLD)
        different["checkout"]["runner"]["ImageVersion"] = "different"
        self.assertEqual(titles(report.performance_charts(c, raw, (different, measurements(), 42))), titles(actual))
        self.assertEqual(report.performance_charts(c | {"mode": "smoke"}, raw, None), [])
        self.assertEqual(report.performance_charts(c, {}, None), [])
        failed = c | {"benchmarks": {"status": "ERROR"}}
        self.assertEqual(report.performance_charts(failed, raw, None), [])
        partial = c | {"benchmarks": {"status": "ERROR", "partial_artifact": True}}
        self.assertEqual(len(report.performance_charts(partial, {"ring": raw["ring"]}, None)), 2)

    def test_graphs_skip_invalid_and_all_zero_values_and_escape_html(self):
        c, raw = fixture(NEW), measurements()
        for row in raw["ring"]["conditions"].values():
            row.update(operations_per_second=0, p95_ns=0, p99_ns=0)
        for row in raw["dictionary"]["levels"]:
            row.update(baseline_compressed_bytes=-1, baseline_compress_ns=None)
        self.assertEqual(report.performance_charts(c, raw, None), [])
        raw["dictionary"]["levels"][0].update(baseline_compressed_bytes=0, dict_compressed_bytes=10)
        graph, = report.performance_charts(c, raw, None)
        self.assertEqual(graph[3], [("Level 1", (0, 10))])
        injected = ("<script>alert(1)</script>", "bytes", ("No dictionary", "With dictionary"), graph[3], graph[4])
        html = "\n".join(report.charts_html([injected]))
        self.assertNotIn("<script>", html)
        self.assertIn("&lt;script&gt;", html)
        self.assertIn('aria-labelledby="graph-title-0"', html)
        self.assertIn('aria-describedby="graph-scale-0"', html)
        self.assertIn('aria-hidden="true"', html)
        self.assertIn('width:0.0000%', html)
        self.assertIn('width:100.0000%', html)
        self.assertIn("10 bytes", html)

    def test_earlier_contract_status_is_compared_by_id(self):
        old = fixture(OLD)
        old.pop("runtime_contract_coverage")
        old["lab_contract_coverage"] = {"rows": [{"id": "LAB-EV-004", "status": "SKIPPED"}]}
        sections = report.compose(fixture(NEW), {}, measurements(), (old, measurements(), 77), None, NEW)
        rows = next(table[1] for title, _, table in sections if title == "Runtime specification coverage")
        self.assertEqual(rows[0][2:4], ("SKIPPED", "PARTIAL"))

    def test_scope_explanations_follow_measured_and_unexecuted_items(self):
        current = fixture(NEW)
        current["runtime_contract_coverage"]["rows"] = [
            {"id": f"VELOX-EV-{number:03}", "status": "PARTIAL" if number == 4 else "PASS"}
            for number in range(1, 7)
        ]
        data = measurements()
        current["benchmarks"]["status"] = "MEASURED"
        sections = dict((title, (notes, tab)) for title, notes, tab in
                        report.compose(current, {}, data, None, "no prior run", NEW))
        self.assertEqual(len(sections["Runtime specification coverage"][1][1]), 6)
        self.assertIn("ELIGIBLE_FOR_REVIEW", sections["Runtime specification coverage"][1][1][0][1])
        self.assertIn("HIL", sections["Stage outcomes"][1][1][5][1])
        self.assertIn("NOT_RUN", sections["How to read evidence statuses"][1][1][-1][0])
        self.assertIn("one process and one thread", " ".join(sections["Current ring measurements"][0]))
        self.assertIn("not four concurrent readers", sections["Current ring measurements"][1][1][-1][1])
        self.assertIn("zero-based", " ".join(sections["Current stalled-reader case"][0]))
        self.assertIn("sums compression-call durations", " ".join(sections["Within-run dictionary control"][0]))
        self.assertIn("not trained on these batches", sections["Dictionary workload"][1][1][3][2])
        self.assertIn("different snapshot", " ".join(sections["Dependency observations"][0]))
        smoke = report.compose(current | {"mode": "smoke"}, {}, {}, None, "no baseline", NEW)
        self.assertNotIn("Dictionary workload", [section[0] for section in smoke])
        self.assertNotIn("Current stalled-reader case", [section[0] for section in smoke])
        self.assertFalse(report.performance_charts(current | {"mode": "smoke"}, {}, None))

    def test_zero_and_missing_measurements(self):
        self.assertEqual(report.delta(0, 2), "Not applicable (baseline is zero)")
        self.assertEqual(report.delta(None, 2), "Not observed")
        self.assertEqual(report.delta(True, 2), "Not observed")
        self.assertEqual(report.decimal(float("nan")), "Not observed")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            report.write_report(root, report.compose({}, {}, {}, None, "no prior run", NEW))
            self.assertIn("No records available.", (root / "report.md").read_text())

    def test_archive_rejects_unknown_or_unsafe_members(self):
        for item in ("../outside", "nested/coverage.json", "private-secret", "coverage.json"):
            with self.subTest(item=item), self.assertRaises(ValueError):
                history.archive(zipped(fixture(OLD), measurements(), item))
        self.assertEqual(history.archive(zipped(fixture(OLD), measurements()))[0]["checkout"]["sha"], OLD)

    def test_baseline_requires_prior_same_mode_main_exact_checkout(self):
        baseline = {"event": "workflow_dispatch", "conclusion": "success", "head_branch": "main",
                    "repository": {"full_name": REPO}, "head_repository": {"full_name": REPO},
                    "run_number": 8, "id": 77, "run_attempt": 1, "head_sha": OLD}
        env = {"GITHUB_REPOSITORY": REPO, "GITHUB_EVENT_NAME": "workflow_dispatch", "GITHUB_REF": "refs/heads/main",
               "GITHUB_RUN_NUMBER": "10", "BASELINE_TOKEN": "fixture-only"}
        calls = []
        def get(_api, path, _token):
            calls.append(path)
            if "workflow" in path:
                return {"workflow_runs": [baseline | {"run_number": 10},
                                        baseline | {"run_number": 9, "head_repository": {"full_name": "fork/demo"}},
                                        baseline | {"run_number": 9, "event": "push"}, baseline]}
            return {"artifacts": [{"name": "velox-runtime-evidence-77-1", "size_in_bytes": 2000, "id": 4, "expired": False}]}
        result, reason = history.acquire("full", NEW, env, get, lambda *_: zipped(fixture(OLD), measurements()))
        self.assertIsNone(reason)
        self.assertEqual(result[2], 77)
        self.assertEqual(len(calls), 2)
        def previous_name(api, path, token):
            response = get(api, path, token)
            if "artifacts" in response:
                response["artifacts"][0]["name"] = "velox-lab-evidence-77-1"
            return response
        self.assertIsNotNone(history.acquire("full", NEW, env, previous_name,
                                            lambda *_: zipped(fixture(OLD), measurements()))[0])
        calls.clear()
        self.assertIsNone(history.acquire("smoke", NEW, env, get)[0])
        self.assertFalse(calls)
        self.assertIsNone(history.acquire("full", NEW, env, get, lambda *_: zipped(fixture(NEW), measurements()))[0])
        self.assertIsNone(history.acquire("full", NEW, env, get, lambda *_: b"not a ZIP")[0])


if __name__ == "__main__":
    unittest.main()
